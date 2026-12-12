//! Phase 4 automation: GUI spawners that emit items/XP, region-scoped
//! auto-mines, and linked-chest storage networks with routing, terminal access
//! and restart-safe persistence.

mod auto_mine;
mod network;
mod spawner;

pub use auto_mine::{
    AutoMine, AutoMineDefinition, AutoMineError, MineTick, MineWorld, TestMineWorld,
};
pub use network::{
    ChestRole, ExtractResult, InsertOutcome, LinkedChest, NetworkError, NetworkItem,
    NetworkSnapshot, RoutingMode, StorageNetwork, TerminalEntry, NETWORK_VERSION,
};
pub use spawner::{Spawner, SpawnerError, SpawnerGui, SpawnerTick};
