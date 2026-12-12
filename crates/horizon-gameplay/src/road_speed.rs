use crate::world::GameplayWorld;
use horizon_core::config::RoadSpeedSettings;
use horizon_core::{BlockPos, Direction};

/// Speed percent for a mounted player standing on a configured road block.
/// Returns 100 (normal speed) when disabled, on foot, or off a road.
pub fn mount_speed_percent(
    world: &impl GameplayWorld,
    mount_pos: BlockPos,
    mounted: bool,
    cfg: &RoadSpeedSettings,
) -> u32 {
    if !cfg.enabled || !mounted {
        return 100;
    }
    speed_on_block_below(world, mount_pos, cfg)
}

/// Speed percent for a player on foot. Foot bonuses are opt-in via
/// `apply_to_foot`; the default is always 100.
pub fn foot_speed_percent(
    world: &impl GameplayWorld,
    feet_pos: BlockPos,
    cfg: &RoadSpeedSettings,
) -> u32 {
    if !cfg.enabled || !cfg.apply_to_foot {
        return 100;
    }
    speed_on_block_below(world, feet_pos, cfg)
}

fn speed_on_block_below(world: &impl GameplayWorld, pos: BlockPos, cfg: &RoadSpeedSettings) -> u32 {
    let ground = pos.offset(Direction::Down);
    world
        .block_at(ground)
        .and_then(|id| cfg.blocks.get(id))
        .copied()
        .unwrap_or(100)
        .min(cfg.max_speed_percent)
}
