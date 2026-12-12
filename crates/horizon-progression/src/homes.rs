use crate::location::{Location, TeleportWorld};
use crate::teleport::{TeleportError, TeleportReason, TeleportRequest, TeleportService};
use horizon_core::config::HomesSettings;
use std::collections::BTreeMap;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum HomeError {
    #[error("homes are disabled by config")]
    Disabled,
    #[error("home name must not be empty")]
    EmptyName,
    #[error("home limit reached (max {max})")]
    MaxHomes { max: usize },
    #[error("unknown home `{0}`")]
    UnknownHome(String),
    #[error(transparent)]
    Teleport(#[from] TeleportError),
}

/// Per-player named homes. Keys are stable player UUID strings so the map can
/// be serialised and shared between servers.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HomeService {
    homes: BTreeMap<String, BTreeMap<String, Location>>,
}

impl HomeService {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_home(
        &mut self,
        player: &str,
        name: &str,
        location: Location,
        max_homes: usize,
    ) -> Result<bool, HomeError> {
        if name.is_empty() {
            return Err(HomeError::EmptyName);
        }
        let homes = self.homes.entry(player.to_string()).or_default();
        let replacing = homes.contains_key(name);
        if !replacing && homes.len() >= max_homes {
            return Err(HomeError::MaxHomes { max: max_homes });
        }
        homes.insert(name.to_string(), location);
        Ok(replacing)
    }

    pub fn get_home(&self, player: &str, name: &str) -> Option<&Location> {
        self.homes.get(player).and_then(|homes| homes.get(name))
    }

    pub fn remove_home(&mut self, player: &str, name: &str) -> bool {
        self.homes
            .get_mut(player)
            .is_some_and(|homes| homes.remove(name).is_some())
    }

    pub fn list_homes(&self, player: &str) -> Vec<String> {
        self.homes
            .get(player)
            .map(|homes| homes.keys().cloned().collect())
            .unwrap_or_default()
    }

    pub fn home_count(&self, player: &str) -> usize {
        self.homes.get(player).map_or(0, BTreeMap::len)
    }

    pub fn all_homes(&self) -> BTreeMap<String, BTreeMap<String, Location>> {
        self.homes.clone()
    }

    pub fn from_homes(homes: BTreeMap<String, BTreeMap<String, Location>>) -> Self {
        Self { homes }
    }

    pub fn request_home(
        &self,
        world: &impl TeleportWorld,
        teleports: &mut TeleportService,
        player: &str,
        name: &str,
        settings: &HomesSettings,
    ) -> Result<TeleportRequest, HomeError> {
        if !settings.enabled {
            return Err(HomeError::Disabled);
        }
        let location = self
            .get_home(player, name)
            .cloned()
            .ok_or_else(|| HomeError::UnknownHome(name.to_string()))?;
        Ok(teleports.request(
            world,
            player,
            location,
            settings.warmup_ticks,
            settings.cooldown_ticks,
            TeleportReason::Home,
        )?)
    }
}
