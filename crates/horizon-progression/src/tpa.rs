use crate::location::{Location, TeleportWorld};
use crate::permissions::has_permission;
use crate::teleport::{TeleportError, TeleportReason, TeleportRequest, TeleportService};
use horizon_core::config::TpaSettings;
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq)]
pub struct TpaRequest {
    pub id: u64,
    pub requester: String,
    pub target: String,
    pub destination: Location,
    pub created_tick: u64,
    pub expires_tick: u64,
}

#[derive(Debug, Error)]
pub enum TpaError {
    #[error("tpa is disabled by config")]
    Disabled,
    #[error("player lacks the tpa permission")]
    NoPermission,
    #[error("cannot request teleport to yourself")]
    SelfRequest,
    #[error("target player `{0}` is offline")]
    TargetOffline(String),
    #[error("player already has a pending tpa request")]
    AlreadyRequested,
    #[error("unknown tpa request {0}")]
    UnknownRequest(u64),
    #[error("request {0} belongs to another player")]
    NotYourRequest(u64),
    #[error("tpa request {0} has expired")]
    Expired(u64),
    #[error("tpa cooldown active until tick {until}")]
    Cooldown { until: u64 },
    #[error(transparent)]
    Teleport(#[from] TeleportError),
}

#[derive(Debug, Default)]
pub struct TpaService {
    requests: BTreeMap<u64, TpaRequest>,
    next_id: u64,
    cooldowns: BTreeMap<String, u64>,
}

impl TpaService {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn request(
        &mut self,
        world: &impl TeleportWorld,
        requester: &str,
        target: &str,
        grants: &BTreeSet<String>,
        settings: &TpaSettings,
    ) -> Result<TpaRequest, TpaError> {
        if !settings.enabled {
            return Err(TpaError::Disabled);
        }
        if !has_permission(grants, &settings.permission) {
            return Err(TpaError::NoPermission);
        }
        if requester == target {
            return Err(TpaError::SelfRequest);
        }
        if self
            .requests
            .values()
            .any(|request| request.requester == requester)
        {
            return Err(TpaError::AlreadyRequested);
        }
        let now = world.current_tick();
        if let Some(until) = self.cooldowns.get(requester) {
            if now < *until {
                return Err(TpaError::Cooldown { until: *until });
            }
        }
        let destination = world
            .player_location(target)
            .ok_or_else(|| TpaError::TargetOffline(target.to_string()))?;
        let id = self.next_id;
        self.next_id += 1;
        let request = TpaRequest {
            id,
            requester: requester.to_string(),
            target: target.to_string(),
            destination,
            created_tick: now,
            expires_tick: now.saturating_add(settings.request_timeout_ticks),
        };
        self.requests.insert(id, request.clone());
        Ok(request)
    }

    pub fn accept(
        &mut self,
        id: u64,
        acceptor: &str,
        world: &mut impl TeleportWorld,
        teleports: &mut TeleportService,
        settings: &TpaSettings,
    ) -> Result<TeleportRequest, TpaError> {
        let request = self
            .requests
            .get(&id)
            .cloned()
            .ok_or(TpaError::UnknownRequest(id))?;
        if request.target != acceptor {
            return Err(TpaError::NotYourRequest(id));
        }
        let now = world.current_tick();
        if now >= request.expires_tick {
            self.requests.remove(&id);
            return Err(TpaError::Expired(id));
        }
        let destination = world
            .player_location(&request.target)
            .unwrap_or(request.destination.clone());
        self.requests.remove(&id);
        match teleports.request(
            world,
            &request.requester,
            destination,
            settings.warmup_ticks,
            settings.cooldown_ticks,
            TeleportReason::Tpa,
        ) {
            Ok(teleport) => {
                self.cooldowns.insert(
                    request.requester.clone(),
                    now.saturating_add(settings.cooldown_ticks),
                );
                Ok(teleport)
            }
            Err(error) => {
                self.requests.insert(id, request);
                Err(TpaError::Teleport(error))
            }
        }
    }

    pub fn deny(&mut self, id: u64, acceptor: &str) -> Result<TpaRequest, TpaError> {
        let request = self
            .requests
            .get(&id)
            .cloned()
            .ok_or(TpaError::UnknownRequest(id))?;
        if request.target != acceptor {
            return Err(TpaError::NotYourRequest(id));
        }
        self.requests.remove(&id);
        Ok(request)
    }

    pub fn expire(&mut self, now: u64) -> Vec<TpaRequest> {
        let expired: Vec<u64> = self
            .requests
            .values()
            .filter(|request| request.expires_tick <= now)
            .map(|request| request.id)
            .collect();
        expired
            .into_iter()
            .filter_map(|id| self.requests.remove(&id))
            .collect()
    }

    pub fn pending_for(&self, target: &str) -> Vec<TpaRequest> {
        self.requests
            .values()
            .filter(|request| request.target == target)
            .cloned()
            .collect()
    }

    pub fn pending_count(&self) -> usize {
        self.requests.len()
    }

    pub fn cooldown_until(&self, player: &str) -> Option<u64> {
        self.cooldowns.get(player).copied()
    }
}
