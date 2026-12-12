use crate::location::{Location, TeleportWorld};
use crate::permissions::has_permission;
use crate::teleport::{TeleportError, TeleportReason, TeleportRequest, TeleportService};
use horizon_core::config::WarpsSettings;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Warp {
    pub name: String,
    pub location: Location,
    pub permission: Option<String>,
    pub description: Option<String>,
}

#[derive(Debug, Error)]
pub enum WarpError {
    #[error("warps are disabled by config")]
    Disabled,
    #[error("warp name must not be empty")]
    EmptyName,
    #[error("unknown warp `{0}`")]
    UnknownWarp(String),
    #[error("player lacks permission for warp `{0}`")]
    NoPermission(String),
    #[error(transparent)]
    Teleport(#[from] TeleportError),
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct WarpService {
    warps: BTreeMap<String, Warp>,
}

impl WarpService {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_warp(
        &mut self,
        name: &str,
        location: Location,
        permission: Option<String>,
        description: Option<String>,
    ) -> Result<bool, WarpError> {
        if name.is_empty() {
            return Err(WarpError::EmptyName);
        }
        let replacing = self.warps.contains_key(name);
        self.warps.insert(
            name.to_string(),
            Warp {
                name: name.to_string(),
                location,
                permission,
                description,
            },
        );
        Ok(replacing)
    }

    pub fn remove_warp(&mut self, name: &str) -> bool {
        self.warps.remove(name).is_some()
    }

    pub fn get_warp(&self, name: &str) -> Option<&Warp> {
        self.warps.get(name)
    }

    pub fn list_warps(&self) -> Vec<String> {
        self.warps.keys().cloned().collect()
    }

    pub fn all_warps(&self) -> BTreeMap<String, Warp> {
        self.warps.clone()
    }

    pub fn from_warps(warps: BTreeMap<String, Warp>) -> Self {
        Self { warps }
    }

    pub fn request_warp(
        &self,
        world: &impl TeleportWorld,
        teleports: &mut TeleportService,
        player: &str,
        grants: &BTreeSet<String>,
        name: &str,
        settings: &WarpsSettings,
    ) -> Result<TeleportRequest, WarpError> {
        if !settings.enabled {
            return Err(WarpError::Disabled);
        }
        if !has_permission(grants, &settings.permission) {
            return Err(WarpError::NoPermission(name.to_string()));
        }
        let warp = self
            .get_warp(name)
            .ok_or_else(|| WarpError::UnknownWarp(name.to_string()))?;
        if let Some(permission) = &warp.permission {
            if !has_permission(grants, permission) {
                return Err(WarpError::NoPermission(name.to_string()));
            }
        }
        Ok(teleports.request(
            world,
            player,
            warp.location.clone(),
            settings.warmup_ticks,
            settings.cooldown_ticks,
            TeleportReason::Warp,
        )?)
    }
}
