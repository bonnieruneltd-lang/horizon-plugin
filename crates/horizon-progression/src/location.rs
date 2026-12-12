use crate::teleport::TeleportError;
use horizon_core::{region_of_block, BlockPos, RegionId};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Location {
    pub world: String,
    pub x: i32,
    pub y: i32,
    pub z: i32,
    pub yaw: f32,
    pub pitch: f32,
}

impl Location {
    pub fn new(world: impl Into<String>, pos: BlockPos) -> Self {
        Self {
            world: world.into(),
            x: pos.x,
            y: pos.y,
            z: pos.z,
            yaw: 0.0,
            pitch: 0.0,
        }
    }

    pub fn with_rotation(mut self, yaw: f32, pitch: f32) -> Self {
        self.yaw = yaw;
        self.pitch = pitch;
        self
    }

    pub fn block_pos(&self) -> BlockPos {
        BlockPos::new(self.x, self.y, self.z)
    }
}

/// World access required for teleports. Region locks are owned by the caller;
/// the progression crate never awaits while holding one.
pub trait TeleportWorld {
    fn region_of(&self, location: &Location) -> RegionId;
    fn is_region_loaded(&self, region: RegionId) -> bool;
    fn current_tick(&self) -> u64;
    fn player_location(&self, player: &str) -> Option<Location>;
    fn teleport_player(
        &mut self,
        player: &str,
        destination: &Location,
    ) -> Result<(), TeleportError>;
}

/// Deterministic headless teleport world.
#[derive(Debug, Clone)]
pub struct TestTeleportWorld {
    regions_x: u32,
    players: BTreeMap<String, Location>,
    loaded: BTreeSet<RegionId>,
    tick: u64,
    teleports: Vec<(String, Location)>,
}

impl Default for TestTeleportWorld {
    fn default() -> Self {
        Self::new(8)
    }
}

impl TestTeleportWorld {
    pub fn new(regions_x: u32) -> Self {
        Self {
            regions_x,
            players: BTreeMap::new(),
            loaded: BTreeSet::new(),
            tick: 0,
            teleports: Vec::new(),
        }
    }

    pub fn load_region(&mut self, region: RegionId) {
        self.loaded.insert(region);
    }

    pub fn set_player(&mut self, player: impl Into<String>, location: Location) {
        self.players.insert(player.into(), location);
    }

    pub fn set_tick(&mut self, tick: u64) {
        self.tick = tick;
    }

    pub fn advance_tick(&mut self) {
        self.tick += 1;
    }

    pub fn teleports(&self) -> &[(String, Location)] {
        &self.teleports
    }

    pub fn location(&self, player: &str) -> Option<&Location> {
        self.players.get(player)
    }
}

impl TeleportWorld for TestTeleportWorld {
    fn region_of(&self, location: &Location) -> RegionId {
        region_of_block(location.x, location.z, self.regions_x)
    }

    fn is_region_loaded(&self, region: RegionId) -> bool {
        self.loaded.contains(&region)
    }

    fn current_tick(&self) -> u64 {
        self.tick
    }

    fn player_location(&self, player: &str) -> Option<Location> {
        self.players.get(player).cloned()
    }

    fn teleport_player(
        &mut self,
        player: &str,
        destination: &Location,
    ) -> Result<(), TeleportError> {
        if !self.players.contains_key(player) {
            return Err(TeleportError::UnknownPlayer(player.to_string()));
        }
        self.players.insert(player.to_string(), destination.clone());
        self.teleports
            .push((player.to_string(), destination.clone()));
        Ok(())
    }
}
