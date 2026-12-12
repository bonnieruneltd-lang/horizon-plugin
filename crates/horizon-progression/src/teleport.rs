use crate::location::{Location, TeleportWorld};
use horizon_core::RegionId;
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum TeleportError {
    #[error("player `{0}` is not online")]
    UnknownPlayer(String),
    #[error("target region {0} is not loaded")]
    UnloadedRegion(RegionId),
    #[error("teleport is not ready: ready at {ready_tick}, now {now}")]
    NotReady { ready_tick: u64, now: u64 },
    #[error("teleport completed on region {actual}, expected {expected}")]
    WrongRegion {
        expected: RegionId,
        actual: RegionId,
    },
    #[error("teleport cooldown active until tick {until}")]
    Cooldown { until: u64 },
    #[error("player already has a pending teleport")]
    Pending,
    #[error("teleport request is no longer pending")]
    StaleRequest,
    #[error("player moved after requesting the teleport")]
    Moved,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeleportReason {
    Home,
    Warp,
    Tpa,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TeleportRequest {
    pub player: String,
    pub destination: Location,
    pub origin: Location,
    pub source_region: RegionId,
    pub target_region: RegionId,
    pub ready_tick: u64,
    pub cooldown_ticks: u64,
    pub reason: TeleportReason,
}

impl TeleportRequest {
    pub fn is_ready(&self, now: u64) -> bool {
        now >= self.ready_tick
    }

    pub fn is_cross_region(&self) -> bool {
        self.source_region != self.target_region
    }
}

/// Warmup/cooldown and cross-region plumbing for teleports. `request` performs
/// no world mutation; `complete` must be called on the target region's tick.
#[derive(Debug, Default)]
pub struct TeleportService {
    cooldowns: BTreeMap<String, u64>,
    pending: BTreeSet<String>,
}

impl TeleportService {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn request(
        &mut self,
        world: &impl TeleportWorld,
        player: &str,
        destination: Location,
        warmup_ticks: u64,
        cooldown_ticks: u64,
        reason: TeleportReason,
    ) -> Result<TeleportRequest, TeleportError> {
        let now = world.current_tick();
        if self.pending.contains(player) {
            return Err(TeleportError::Pending);
        }
        if let Some(until) = self.cooldowns.get(player) {
            if now < *until {
                return Err(TeleportError::Cooldown { until: *until });
            }
        }
        let source = world
            .player_location(player)
            .ok_or_else(|| TeleportError::UnknownPlayer(player.to_string()))?;
        let source_region = world.region_of(&source);
        let target_region = world.region_of(&destination);
        if !world.is_region_loaded(target_region) {
            return Err(TeleportError::UnloadedRegion(target_region));
        }
        self.pending.insert(player.to_string());
        Ok(TeleportRequest {
            player: player.to_string(),
            destination,
            origin: source,
            source_region,
            target_region,
            ready_tick: now.saturating_add(warmup_ticks),
            cooldown_ticks,
            reason,
        })
    }

    /// Performs the teleport. The caller must run this on `request.target_region`
    /// (for cross-region requests, after posting the work there).
    pub fn complete(
        &mut self,
        world: &mut impl TeleportWorld,
        request: &TeleportRequest,
        current_region: RegionId,
    ) -> Result<(), TeleportError> {
        if current_region != request.target_region {
            return Err(TeleportError::WrongRegion {
                expected: request.target_region,
                actual: current_region,
            });
        }
        if !self.pending.contains(&request.player) {
            return Err(TeleportError::StaleRequest);
        }
        let now = world.current_tick();
        let moved = match world.player_location(&request.player) {
            Some(location) => {
                location.world != request.origin.world
                    || location.block_pos() != request.origin.block_pos()
            }
            None => true,
        };
        if moved {
            self.pending.remove(&request.player);
            return Err(TeleportError::Moved);
        }
        if now < request.ready_tick {
            return Err(TeleportError::NotReady {
                ready_tick: request.ready_tick,
                now,
            });
        }
        if !world.is_region_loaded(request.target_region) {
            return Err(TeleportError::UnloadedRegion(request.target_region));
        }
        world.teleport_player(&request.player, &request.destination)?;
        self.pending.remove(&request.player);
        self.cooldowns.insert(
            request.player.clone(),
            now.saturating_add(request.cooldown_ticks),
        );
        Ok(())
    }

    pub fn cancel(&mut self, player: &str) -> bool {
        self.pending.remove(player)
    }

    pub fn is_pending(&self, player: &str) -> bool {
        self.pending.contains(player)
    }

    pub fn cooldown_until(&self, player: &str) -> Option<u64> {
        self.cooldowns.get(player).copied()
    }
}
