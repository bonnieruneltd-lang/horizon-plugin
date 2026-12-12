//! Phase 1 small gameplay: leaf decay, vein miner, tree felling, player heads,
//! road speed and deterministic dropped-item stacking.
//!
//! Every feature is a pure function over a [`GameplayWorld`] plus per-player
//! [`PlayerSession`] state. There is no global mutable state, so two players in
//! different regions can never affect each other.

mod item_stacking;
mod leaf_decay;
mod player;
mod player_heads;
mod road_speed;
mod tree_felling;
mod vein_miner;
mod world;

pub use item_stacking::{DroppedItem, DroppedStack, ItemStacker, Pickup, SpawnResult};
pub use leaf_decay::{apply_leaf_decay, plan_leaf_decay, LeafDecayPlan};
pub use player::{PlayerSession, SkinTexture, Tool};
pub use player_heads::{build_player_head, roll_player_head, PlayerProfile};
pub use road_speed::{foot_speed_percent, mount_speed_percent};
pub use tree_felling::{fell_tree, FellError, FellResult};
pub use vein_miner::{vein_mine, VeinError, VeinMineResult};
pub use world::{is_leaves, is_log, GameplayWorld, TestWorld};
