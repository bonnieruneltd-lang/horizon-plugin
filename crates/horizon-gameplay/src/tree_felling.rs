use crate::player::PlayerSession;
use crate::world::{is_log, neighbours, GameplayWorld};
use horizon_core::config::TreeFellingSettings;
use horizon_core::BlockPos;
use std::collections::{BTreeSet, VecDeque};
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FellError {
    #[error("tree felling is disabled by config")]
    Disabled,
    #[error("player lacks the tree felling permission")]
    NoPermission,
    #[error("broken block is not a log")]
    NotALog,
    #[error("tool does not have enough durability")]
    NoDurability,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FellResult {
    pub logs: Vec<BlockPos>,
    pub protected: Vec<BlockPos>,
    pub sapling: Option<BlockPos>,
    pub durability_used: u32,
}

/// Fells the connected log chain around `origin`, region-local, protecting
/// player-placed logs when configured and replanting the matching sapling at the
/// lowest felled log.
pub fn fell_tree(
    world: &mut impl GameplayWorld,
    origin: BlockPos,
    player: &mut PlayerSession,
    cfg: &TreeFellingSettings,
) -> Result<FellResult, FellError> {
    if !cfg.enabled {
        return Err(FellError::Disabled);
    }
    if !player.has_permission(&cfg.permission) {
        return Err(FellError::NoPermission);
    }
    let origin_id = world.block_at(origin).ok_or(FellError::NotALog)?;
    if !is_log(origin_id) {
        return Err(FellError::NotALog);
    }

    let mut cap = cfg.max_logs;
    if let Some(durability) = player.durability() {
        cap = cap.min((durability / cfg.durability_per_log) as usize);
    }
    if cap == 0 {
        return Err(FellError::NoDurability);
    }

    let region = world.region_of(origin);
    let mut seen = BTreeSet::new();
    let mut queue = VecDeque::new();
    seen.insert(origin);
    queue.push_back(origin);
    let mut fells: Vec<(BlockPos, String)> = Vec::new();
    let mut protected = Vec::new();
    while let Some(pos) = queue.pop_front() {
        if world.region_of(pos) != region {
            continue;
        }
        let Some(id) = world.block_at(pos) else {
            continue;
        };
        if !is_log(id) {
            continue;
        }
        if cfg.protect_player_placed && world.is_player_placed(pos) {
            protected.push(pos);
        } else if fells.len() < cap {
            fells.push((pos, id.to_string()));
        }
        for neighbour in neighbours(pos) {
            if world.region_of(neighbour) == region {
                if let Some(neighbour_id) = world.block_at(neighbour) {
                    if is_log(neighbour_id) && seen.insert(neighbour) {
                        queue.push_back(neighbour);
                    }
                }
            }
        }
    }

    fells.sort_by_key(|(pos, _)| *pos);
    protected.sort_unstable();
    let base = fells
        .iter()
        .find(|(pos, _)| *pos == origin)
        .or_else(|| fells.iter().min_by_key(|(pos, _)| (pos.y, pos.x, pos.z)))
        .cloned();
    for (pos, _) in &fells {
        world.set_block(*pos, None);
    }

    let sapling = match (&base, cfg.auto_replant) {
        (Some((base_pos, base_log)), true) => cfg.saplings.get(base_log).and_then(|sapling| {
            if world.block_at(*base_pos).is_none() {
                world.set_block(*base_pos, Some(sapling));
                Some(*base_pos)
            } else {
                None
            }
        }),
        _ => None,
    };

    let durability_used = fells.len() as u32 * cfg.durability_per_log;
    player.consume_durability(durability_used);
    Ok(FellResult {
        logs: fells.into_iter().map(|(pos, _)| pos).collect(),
        protected,
        sapling,
        durability_used,
    })
}
