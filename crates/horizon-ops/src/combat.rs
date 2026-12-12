use horizon_core::config::{CombatSettings, LogoutPenalty};
use std::collections::BTreeMap;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagResult {
    pub attacker_until: u64,
    pub victim_until: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogoutResult {
    pub tagged: bool,
    pub drop_items: bool,
    pub kill: bool,
    pub xp_loss_percent: u8,
}

#[derive(Debug, Clone, Default)]
pub struct CombatTagService {
    tags: BTreeMap<String, u64>,
}

impl CombatTagService {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tag(
        &mut self,
        attacker: &str,
        victim: &str,
        now: u64,
        settings: &CombatSettings,
    ) -> Result<TagResult, CombatError> {
        if !settings.enabled {
            return Err(CombatError::Disabled);
        }
        if attacker == victim || attacker.is_empty() || victim.is_empty() {
            return Err(CombatError::SamePlayer);
        }
        let until = now.saturating_add(settings.tag_duration_ticks);
        let attacker_until = self.tags.get(attacker).copied().unwrap_or(0).max(until);
        let victim_until = self.tags.get(victim).copied().unwrap_or(0).max(until);
        self.tags.insert(attacker.to_string(), attacker_until);
        self.tags.insert(victim.to_string(), victim_until);
        Ok(TagResult {
            attacker_until,
            victim_until,
        })
    }

    pub fn is_tagged(&self, player: &str, now: u64) -> bool {
        self.tags.get(player).is_some_and(|until| now < *until)
    }

    pub fn remaining(&self, player: &str, now: u64) -> u64 {
        self.tags
            .get(player)
            .map(|until| until.saturating_sub(now))
            .unwrap_or(0)
    }

    pub fn can_teleport(&self, player: &str, now: u64, settings: &CombatSettings) -> bool {
        !(settings.enabled && settings.prevent_teleport && self.is_tagged(player, now))
    }

    pub fn on_logout(&mut self, player: &str, now: u64, settings: &CombatSettings) -> LogoutResult {
        let tagged = self.is_tagged(player, now);
        self.tags.remove(player);
        if !tagged {
            return LogoutResult {
                tagged: false,
                drop_items: false,
                kill: false,
                xp_loss_percent: 0,
            };
        }
        let (drop_items, kill) = match settings.logout_penalty {
            LogoutPenalty::None => (false, false),
            LogoutPenalty::DropItems => (true, false),
            LogoutPenalty::Kill => (false, true),
            LogoutPenalty::DropAndKill => (true, true),
        };
        LogoutResult {
            tagged,
            drop_items,
            kill,
            xp_loss_percent: settings.xp_loss_percent,
        }
    }

    /// Drops expired tags. Safe to call at a tick boundary.
    pub fn tick(&mut self, now: u64) {
        self.tags.retain(|_, until| *until > now);
    }

    pub fn clear(&mut self, player: &str) -> bool {
        self.tags.remove(player).is_some()
    }

    pub fn active(&self, now: u64) -> Vec<String> {
        self.tags
            .iter()
            .filter(|(_, until)| now < **until)
            .map(|(player, _)| player.clone())
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CombatError {
    #[error("combat tagging is disabled by config")]
    Disabled,
    #[error("attacker and victim must be different players")]
    SamePlayer,
}
