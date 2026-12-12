use crate::error::MoveRefusal;
use crate::rules::PistonRules;
use crate::snapshot::BlockEntitySnapshot;
use crate::world::{BlockKind, PistonWorld};
use horizon_core::{BlockPos, Direction, RegionId};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PistonAction {
    Push,
    Pull,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PistonMoveRequest {
    pub piston_pos: BlockPos,
    pub direction: Direction,
    pub action: PistonAction,
}

impl PistonMoveRequest {
    pub fn push(piston_pos: BlockPos, direction: Direction) -> Self {
        Self {
            piston_pos,
            direction,
            action: PistonAction::Push,
        }
    }

    pub fn pull(piston_pos: BlockPos, direction: Direction) -> Self {
        Self {
            piston_pos,
            direction,
            action: PistonAction::Pull,
        }
    }
}

/// One block in the move chain, nearest to the piston first.
#[derive(Debug, Clone)]
pub struct PlannedBlock {
    pub source: BlockPos,
    pub destination: BlockPos,
    pub kind: BlockKind,
    pub snapshot: Option<BlockEntitySnapshot>,
}

#[derive(Debug, Clone)]
pub struct PistonMovePlan {
    pub entries: Vec<PlannedBlock>,
    pub source_region: RegionId,
    /// Destination regions, ascending (lock order).
    pub destination_regions: Vec<RegionId>,
    /// Source plus destination regions, ascending; all become dirty because
    /// both the vacated and occupied chunks must be saved.
    pub dirty_regions: Vec<RegionId>,
    pub action: PistonAction,
}

impl PistonMovePlan {
    pub fn chain_len(&self) -> usize {
        self.entries.len()
    }

    pub fn moved_stacks(&self) -> usize {
        self.entries
            .iter()
            .filter_map(|entry| entry.snapshot.as_ref())
            .map(BlockEntitySnapshot::stack_count)
            .sum()
    }

    /// The destination that was air before the move: farthest block for a
    /// push, nearest block for a pull.
    pub fn head_destination(&self) -> BlockPos {
        match self.action {
            PistonAction::Push => self.entries.last().expect("non-empty plan").destination,
            PistonAction::Pull => self.entries.first().expect("non-empty plan").destination,
        }
    }
}

/// Observable execution trace. The world mutations are performed under one
/// synchronous call (no observer can interleave), but the trace proves the
/// documented order: clear farthest-first, place, restore, notify.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveReceipt {
    pub chain_len: usize,
    pub moved_entities: usize,
    pub moved_stacks: usize,
    pub cleared: Vec<BlockPos>,
    pub placed: Vec<BlockPos>,
    pub restored: Vec<BlockPos>,
    pub notified: Vec<(BlockPos, Direction)>,
    pub dirty_regions: Vec<RegionId>,
}

impl MoveReceipt {
    pub fn restored_entities(&self) -> usize {
        self.restored.len()
    }
}

#[derive(Debug)]
pub enum MoveOutcome {
    Moved(Box<MoveReceipt>),
    /// The source is untouched; the caller must post this to `target_region`
    /// and call [`apply_deferred`] on that region's next tick.
    Deferred(Box<PendingMove>),
    Refused(MoveRefusal),
    NothingToMove,
}

impl MoveOutcome {
    pub fn receipt(&self) -> Option<&MoveReceipt> {
        match self {
            MoveOutcome::Moved(receipt) => Some(receipt),
            _ => None,
        }
    }

    pub fn pending(&self) -> Option<&PendingMove> {
        match self {
            MoveOutcome::Deferred(pending) => Some(pending),
            _ => None,
        }
    }

    pub fn refusal(&self) -> Option<&MoveRefusal> {
        match self {
            MoveOutcome::Refused(refusal) => Some(refusal),
            _ => None,
        }
    }
}

#[derive(Debug)]
pub struct PendingMove {
    plan: PistonMovePlan,
    target_region: RegionId,
}

impl PendingMove {
    pub fn plan(&self) -> &PistonMovePlan {
        &self.plan
    }

    pub fn target_region(&self) -> RegionId {
        self.target_region
    }

    pub fn chain_len(&self) -> usize {
        self.plan.chain_len()
    }
}

struct ChainEntry {
    pos: BlockPos,
    kind: BlockKind,
}

/// Runs the pushable-storage pipeline. No world mutation happens until every
/// refusal check has passed. The call is synchronous: no lock is held across
/// an `await`, and cross-region `allow` requires the caller to hold both
/// regions' locks in ascending `RegionId` order.
pub fn piston_move(
    world: &mut impl PistonWorld,
    request: &PistonMoveRequest,
    rules: &PistonRules,
) -> MoveOutcome {
    if !rules.pushable_storage {
        return MoveOutcome::Refused(MoveRefusal::Disabled);
    }
    if request.action == PistonAction::Pull && !rules.sticky_pull {
        return MoveOutcome::Refused(MoveRefusal::StickyPullDenied);
    }

    let (start, move_dir) = match request.action {
        PistonAction::Push => (
            request.piston_pos.offset(request.direction),
            request.direction,
        ),
        // A retracting sticky piston pulls the block two blocks in front into
        // the head position.
        PistonAction::Pull => (
            request
                .piston_pos
                .offset(request.direction)
                .offset(request.direction),
            request.direction.opposite(),
        ),
    };

    let mut chain: Vec<ChainEntry> = Vec::new();
    let mut cursor = start;
    loop {
        let kind = world.block(cursor);
        if kind == BlockKind::Air {
            break;
        }
        // This pipeline moves storage containers. A non-container block (for
        // example stone) terminates the chain and becomes the destination to
        // validate: an occupied destination refuses the move instead of being
        // pushed along (section 2.6 item 6).
        if !kind.is_container() {
            break;
        }
        if chain.len() >= rules.max_piston_chain {
            return MoveOutcome::Refused(MoveRefusal::ChainTooLong {
                max: rules.max_piston_chain,
            });
        }
        chain.push(ChainEntry { pos: cursor, kind });
        cursor = cursor.offset(move_dir);
    }

    if chain.is_empty() {
        return MoveOutcome::NothingToMove;
    }

    let head_destination = match request.action {
        PistonAction::Push => chain.last().expect("non-empty").pos.offset(move_dir),
        PistonAction::Pull => chain.first().expect("non-empty").pos.offset(move_dir),
    };
    if !world.block(head_destination).is_replaceable() {
        return MoveOutcome::Refused(MoveRefusal::OccupiedDestination {
            pos: head_destination,
        });
    }

    let mut entries = Vec::with_capacity(chain.len());
    for entry in &chain {
        let destination = entry.pos.offset(move_dir);
        if world.has_blocking_entity(destination) {
            return MoveOutcome::Refused(MoveRefusal::BlockedByEntity { pos: destination });
        }
        let snapshot = match entry.kind.be_kind() {
            Some(expected) => match world.block_entity(entry.pos) {
                Some(entity) if entity.kind == expected => {
                    match BlockEntitySnapshot::capture(entity) {
                        Ok(snapshot) => Some(snapshot),
                        Err(refusal) => return MoveOutcome::Refused(refusal),
                    }
                }
                Some(entity) => {
                    return MoveOutcome::Refused(MoveRefusal::BlockEntityKindMismatch {
                        pos: entry.pos,
                        block: entry.kind,
                        entity: entity.kind,
                    });
                }
                None => {
                    return MoveOutcome::Refused(MoveRefusal::MissingBlockEntity {
                        pos: entry.pos,
                    });
                }
            },
            None => {
                if let Some(entity) = world.block_entity(entry.pos) {
                    return MoveOutcome::Refused(MoveRefusal::BlockEntityKindMismatch {
                        pos: entry.pos,
                        block: entry.kind,
                        entity: entity.kind,
                    });
                }
                None
            }
        };
        entries.push(PlannedBlock {
            source: entry.pos,
            destination,
            kind: entry.kind,
            snapshot,
        });
    }

    if let Err(refusal) = validate_double_chests(world, &entries, rules) {
        return MoveOutcome::Refused(refusal);
    }

    let source_region = world.region_of(request.piston_pos);
    let destination_regions: Vec<RegionId> = entries
        .iter()
        .map(|entry| world.region_of(entry.destination))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let foreign: Vec<RegionId> = destination_regions
        .iter()
        .copied()
        .filter(|region| *region != source_region)
        .collect();

    let mut deferred_target = None;
    if foreign.is_empty() {
        if let Some(unloaded) = destination_regions
            .iter()
            .find(|region| !world.is_region_loaded(**region))
        {
            match rules.cross_region_move {
                horizon_core::config::CrossRegionMove::Allow => {
                    return MoveOutcome::Refused(MoveRefusal::UnloadedDestination {
                        region: *unloaded,
                    });
                }
                horizon_core::config::CrossRegionMove::Cancel => {
                    return MoveOutcome::Refused(MoveRefusal::CrossRegionDenied {
                        source_region,
                        destination: *unloaded,
                    });
                }
                horizon_core::config::CrossRegionMove::Defer => {
                    deferred_target = Some(source_region);
                }
            }
        }
    } else {
        match rules.cross_region_move {
            horizon_core::config::CrossRegionMove::Allow => {
                if let Some(unloaded) = destination_regions
                    .iter()
                    .find(|region| !world.is_region_loaded(**region))
                {
                    return MoveOutcome::Refused(MoveRefusal::UnloadedDestination {
                        region: *unloaded,
                    });
                }
            }
            horizon_core::config::CrossRegionMove::Cancel => {
                return MoveOutcome::Refused(MoveRefusal::CrossRegionDenied {
                    source_region,
                    destination: foreign[0],
                });
            }
            horizon_core::config::CrossRegionMove::Defer => {
                if foreign.len() > 1 {
                    return MoveOutcome::Refused(MoveRefusal::MultipleForeignRegions {
                        regions: foreign,
                    });
                }
                deferred_target = Some(foreign[0]);
            }
        }
    }

    let mut dirty_regions: BTreeSet<RegionId> = destination_regions.iter().copied().collect();
    dirty_regions.insert(source_region);
    let plan = PistonMovePlan {
        entries,
        source_region,
        destination_regions,
        dirty_regions: dirty_regions.into_iter().collect(),
        action: request.action,
    };
    if let Some(target_region) = deferred_target {
        return MoveOutcome::Deferred(Box::new(PendingMove {
            plan,
            target_region,
        }));
    }
    MoveOutcome::Moved(Box::new(execute(world, &plan)))
}

/// Applies a move that was deferred to another region's next tick. The source
/// stayed untouched while deferred; it is validated again before the commit.
pub fn apply_deferred(
    world: &mut impl PistonWorld,
    pending: PendingMove,
    rules: &PistonRules,
) -> MoveOutcome {
    if !rules.pushable_storage {
        return MoveOutcome::Refused(MoveRefusal::Disabled);
    }
    if plan_action_is_pull(&pending) && !rules.sticky_pull {
        return MoveOutcome::Refused(MoveRefusal::StickyPullDenied);
    }
    let PendingMove {
        plan,
        target_region,
    } = pending;

    if !world.is_region_loaded(target_region) {
        return MoveOutcome::Refused(MoveRefusal::UnloadedDestination {
            region: target_region,
        });
    }
    for region in &plan.destination_regions {
        if !world.is_region_loaded(*region) {
            return MoveOutcome::Refused(MoveRefusal::UnloadedDestination { region: *region });
        }
    }
    if let Err(refusal) = validate_sources(world, &plan) {
        return MoveOutcome::Refused(refusal);
    }
    if let Err(refusal) = validate_head_destination(world, &plan) {
        return MoveOutcome::Refused(refusal);
    }
    if let Err(refusal) = validate_double_chests(world, &plan.entries, rules) {
        return MoveOutcome::Refused(refusal);
    }
    MoveOutcome::Moved(Box::new(execute(world, &plan)))
}

fn plan_action_is_pull(pending: &PendingMove) -> bool {
    pending.plan.action == PistonAction::Pull
}

fn validate_head_destination(
    world: &impl PistonWorld,
    plan: &PistonMovePlan,
) -> Result<(), MoveRefusal> {
    let head = plan.head_destination();
    if !world.block(head).is_replaceable() {
        return Err(MoveRefusal::OccupiedDestination { pos: head });
    }
    Ok(())
}

fn validate_sources(world: &impl PistonWorld, plan: &PistonMovePlan) -> Result<(), MoveRefusal> {
    for entry in &plan.entries {
        if world.block(entry.source) != entry.kind {
            return Err(MoveRefusal::SourceChanged { pos: entry.source });
        }
        match (&entry.snapshot, world.block_entity(entry.source)) {
            (Some(snapshot), Some(entity))
                if entity.kind == snapshot.kind() && entity == snapshot.entity() => {}
            (None, None) => {}
            _ => return Err(MoveRefusal::SourceChanged { pos: entry.source }),
        }
    }
    Ok(())
}

fn chest_partner(world: &impl PistonWorld, pos: BlockPos, kind: BlockKind) -> Option<BlockPos> {
    [
        Direction::North,
        Direction::East,
        Direction::South,
        Direction::West,
    ]
    .into_iter()
    .map(|direction| pos.offset(direction))
    .find(|candidate| world.block(*candidate) == kind)
}

fn validate_double_chests(
    world: &impl PistonWorld,
    entries: &[PlannedBlock],
    rules: &PistonRules,
) -> Result<(), MoveRefusal> {
    if !rules.require_both_chests() {
        return Ok(());
    }
    let sources: BTreeSet<BlockPos> = entries.iter().map(|entry| entry.source).collect();
    for entry in entries {
        if !entry.kind.is_chest() {
            continue;
        }
        if let Some(partner) = chest_partner(world, entry.source, entry.kind) {
            if !sources.contains(&partner) {
                return Err(MoveRefusal::MissingDoubleChestHalf {
                    pos: entry.source,
                    partner,
                });
            }
        }
    }
    Ok(())
}

fn execute(world: &mut impl PistonWorld, plan: &PistonMovePlan) -> MoveReceipt {
    let mut receipt = MoveReceipt {
        chain_len: plan.chain_len(),
        moved_entities: 0,
        moved_stacks: plan.moved_stacks(),
        cleared: Vec::with_capacity(plan.chain_len()),
        placed: Vec::with_capacity(plan.chain_len()),
        restored: Vec::with_capacity(plan.chain_len()),
        notified: Vec::new(),
        dirty_regions: plan.dirty_regions.clone(),
    };

    // 4. Clear farthest-first so no intermediate state can duplicate contents.
    for entry in plan.entries.iter().rev() {
        world.clear_block(entry.source);
        receipt.cleared.push(entry.source);
    }

    // 5. Place blocks and states.
    for entry in &plan.entries {
        world.place_block(entry.destination, entry.kind);
        receipt.placed.push(entry.destination);
    }

    // 6. Restore every block entity from its Arc snapshot.
    for entry in &plan.entries {
        if let Some(snapshot) = &entry.snapshot {
            world.restore_block_entity(entry.destination, snapshot.restore(entry.destination));
            receipt.restored.push(entry.destination);
            receipt.moved_entities += 1;
        }
    }

    // 7. Mark source and destination regions dirty in ascending id order, then
    // notify neighbours in vanilla expansion order for both vacated and
    // occupied positions.
    for region in &plan.dirty_regions {
        world.mark_region_dirty(*region);
    }
    for entry in plan.entries.iter().rev() {
        for direction in Direction::EXPANSION_ORDER {
            world.notify_neighbour(entry.source, direction);
            receipt.notified.push((entry.source, direction));
        }
    }
    for entry in &plan.entries {
        for direction in Direction::EXPANSION_ORDER {
            world.notify_neighbour(entry.destination, direction);
            receipt.notified.push((entry.destination, direction));
        }
    }

    receipt
}
