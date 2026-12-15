//! Shared primitives for Horizon: region ids, block positions, directions and
//! the typed world-rules configuration.

pub mod config;
pub mod pos;
pub mod region;
pub mod wire;

pub use config::WorldRules;
pub use pos::{BlockPos, Direction};
pub use region::{region_of_block, RegionId};
