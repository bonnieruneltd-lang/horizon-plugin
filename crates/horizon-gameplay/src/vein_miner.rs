use crate::player::PlayerSession;
use crate::world::{neighbours, GameplayWorld};
use horizon_core::config::VeinMinerSettings;
use horizon_core::BlockPos;
use std::collections::{BTreeSet, VecDeque};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum VeinError {
    #[error("vein miner is disabled by config")]
    Disabled,
    #[error("player lacks the vein miner permission")]
    NoPermission,
    #[error("player toggled vein miner off")]
    ToggledOff,
    #[error("broken block is not part of a configured vein group")]
    NotVein,
    #[error("tool does not have enough durability")]
    NoDurability,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VeinMineResult {
    pub group: String,
    pub blocks: Vec<BlockPos>,
    pub durability_used: u32,
}

/// Mines the connected vein group around `origin`, region-local, capped by the
/// group/global limit and the player's remaining tool durability.
pub fn vein_mine(
    world: &mut impl GameplayWorld,
    origin: BlockPos,
    player: &mut PlayerSession,
    cfg: &VeinMinerSettings,
) -> Result<VeinMineResult, VeinError> {
    if !cfg.enabled {
        return Err(VeinError::Disabled);
    }
    if !player.vein_miner_enabled {
        return Err(VeinError::ToggledOff);
    }
    if !player.has_permission(&cfg.permission) {
        return Err(VeinError::NoPermission);
    }
    let origin_id = world
        .block_at(origin)
        .ok_or(VeinError::NotVein)?
        .to_string();
    let (group_name, group) = cfg
        .groups
        .iter()
        .find(|(_, group)| group.blocks.iter().any(|block| block == &origin_id))
        .ok_or(VeinError::NotVein)?;

    let mut cap = group.max_blocks.unwrap_or(cfg.max_blocks);
    if let Some(durability) = player.durability() {
        cap = cap.min((durability / cfg.durability_per_block) as usize);
    }
    if cap == 0 {
        return Err(VeinError::NoDurability);
    }

    let region = world.region_of(origin);
    let mut seen = BTreeSet::new();
    let mut queue = VecDeque::new();
    seen.insert(origin);
    queue.push_back(origin);
    let mut blocks = Vec::new();
    while let Some(pos) = queue.pop_front() {
        blocks.push(pos);
        if blocks.len() >= cap {
            break;
        }
        for neighbour in neighbours(pos) {
            if world.region_of(neighbour) != region || !seen.insert(neighbour) {
                continue;
            }
            if world
                .block_at(neighbour)
                .is_some_and(|id| group.blocks.iter().any(|block| block == id))
            {
                queue.push_back(neighbour);
            }
        }
    }
    blocks.sort_unstable();

    let durability_used = blocks.len() as u32 * cfg.durability_per_block;
    player.consume_durability(durability_used);
    for pos in &blocks {
        world.set_block(*pos, None);
    }
    Ok(VeinMineResult {
        group: group_name.clone(),
        blocks,
        durability_used,
    })
}
