mod common;

use common::*;
use horizon_blockentity::{BlockEntity, BlockEntityKind};
use horizon_core::config::CrossRegionMove;
use horizon_core::{BlockPos, Direction, RegionId};
use horizon_storage::{
    apply_deferred, piston_move, BlockEntitySnapshot, BlockKind, MoveOutcome, MoveRefusal,
    PistonAction, PistonMoveRequest, PistonWorld,
};
use std::sync::{Arc, Mutex};

#[test]
fn air_in_front_is_a_no_op() {
    let mut world = world(&[0]);
    let outcome = piston_move(
        &mut world,
        &PistonMoveRequest::push(BlockPos::new(1, 64, 0), Direction::East),
        &rules(),
    );
    assert!(matches!(outcome, MoveOutcome::NothingToMove));
}

#[test]
fn disabled_flag_refuses_before_reading_the_world() {
    let mut world = world(&[0]);
    let mut rules = rules();
    rules.pushable_storage = false;
    let outcome = piston_move(
        &mut world,
        &PistonMoveRequest::push(BlockPos::new(0, 64, 0), Direction::East),
        &rules,
    );
    assert!(matches!(
        outcome,
        MoveOutcome::Refused(MoveRefusal::Disabled)
    ));
}

#[test]
fn chain_allows_twelve_containers_and_refuses_thirteen() {
    let mut world = world(&[0]);
    for i in 0..12 {
        let pos = BlockPos::new(1 + i, 64, 0);
        world.insert_container(pos, barrel(pos));
    }
    let receipt = piston_move(
        &mut world,
        &PistonMoveRequest::push(BlockPos::new(0, 64, 0), Direction::East),
        &rules(),
    )
    .receipt()
    .expect("12 containers fit")
    .clone();
    assert_eq!(receipt.chain_len, 12);
    assert_eq!(world.chest_count(), 0);
    assert_eq!(world.entities().len(), 12);
    assert!(world.block_entity(BlockPos::new(13, 64, 0)).is_some());
    assert!(world.block_entity(BlockPos::new(1, 64, 0)).is_none());

    let mut too_long = common::world(&[0]);
    for i in 0..13 {
        let pos = BlockPos::new(1 + i, 64, 0);
        too_long.insert_container(pos, barrel(pos));
    }
    let outcome = piston_move(
        &mut too_long,
        &PistonMoveRequest::push(BlockPos::new(0, 64, 0), Direction::East),
        &rules(),
    );
    assert!(matches!(
        outcome,
        MoveOutcome::Refused(MoveRefusal::ChainTooLong { max: 12 })
    ));
    assert_eq!(too_long.entities().len(), 13, "refusal leaves everything");
}

#[test]
fn sticky_pull_is_denied_by_default_and_works_when_enabled() {
    let mut world = world(&[0]);
    let source = BlockPos::new(2, 64, 0);
    let before = chest(source, vec![fancy_item(0)]);
    world.insert_container(source, before.clone());

    let denied = piston_move(
        &mut world,
        &PistonMoveRequest::pull(BlockPos::new(0, 64, 0), Direction::East),
        &rules(),
    );
    assert!(matches!(
        denied,
        MoveOutcome::Refused(MoveRefusal::StickyPullDenied)
    ));
    assert_eq!(world.block(source), BlockKind::Chest);

    let mut rules = rules();
    rules.sticky_pull = true;
    let destination = BlockPos::new(1, 64, 0);
    let receipt = piston_move(
        &mut world,
        &PistonMoveRequest::pull(BlockPos::new(0, 64, 0), Direction::East),
        &rules,
    )
    .receipt()
    .expect("pull enabled")
    .clone();
    assert_eq!(receipt.chain_len, 1);
    assert_eq!(world.block(source), BlockKind::Air);
    assert_preserved(
        &before,
        world.block_entity(destination).unwrap(),
        destination,
    );
}

#[test]
fn blocking_entity_and_unexpected_entity_are_refused_atomically() {
    let mut world = world(&[0]);
    let source = BlockPos::new(1, 64, 0);
    let destination = BlockPos::new(2, 64, 0);
    let before = chest(source, vec![fancy_item(0)]);
    world.insert_container(source, before.clone());
    world.add_blocking_entity(destination);
    let outcome = piston_move(
        &mut world,
        &PistonMoveRequest::push(BlockPos::new(0, 64, 0), Direction::East),
        &rules(),
    );
    assert!(matches!(
        outcome,
        MoveOutcome::Refused(MoveRefusal::BlockedByEntity { pos }) if pos == destination
    ));
    assert_eq!(world.block(source), BlockKind::Chest);
    assert_eq!(world.entity_count(), 1);
}

#[test]
fn missing_or_mismatched_block_entities_are_refused_atomically() {
    let mut world = world(&[0]);
    world.set_block(BlockPos::new(1, 64, 0), BlockKind::Chest);
    let outcome = piston_move(
        &mut world,
        &PistonMoveRequest::push(BlockPos::new(0, 64, 0), Direction::East),
        &rules(),
    );
    assert!(matches!(
        outcome,
        MoveOutcome::Refused(MoveRefusal::MissingBlockEntity { .. })
    ));

    let mut mismatch = common::world(&[0]);
    let pos = BlockPos::new(1, 64, 0);
    mismatch.set_block(pos, BlockKind::Barrel);
    let wrong = BlockEntity::new(BlockEntityKind::Furnace, pos);
    mismatch.restore_block_entity(pos, wrong);
    let outcome = piston_move(
        &mut mismatch,
        &PistonMoveRequest::push(BlockPos::new(0, 64, 0), Direction::East),
        &rules(),
    );
    assert!(matches!(
        outcome,
        MoveOutcome::Refused(MoveRefusal::BlockEntityKindMismatch { .. })
    ));
    assert_eq!(mismatch.entity_count(), 1);
}

#[test]
fn unsupported_block_entities_cannot_be_snapshotted() {
    let entity = BlockEntity::new(BlockEntityKind::BrewingStand, BlockPos::new(1, 64, 0));
    assert!(matches!(
        BlockEntitySnapshot::capture(&entity),
        Err(MoveRefusal::UnsupportedBlockEntity {
            kind: BlockEntityKind::BrewingStand
        })
    ));
}

#[test]
fn unloaded_and_cancelled_cross_region_moves_leave_the_source_untouched() {
    let mut world = world(&[0]);
    let source = BlockPos::new(511, 64, 0);
    let before = chest(source, vec![fancy_item(0)]);
    world.insert_container(source, before.clone());

    let mut allow = rules();
    allow.cross_region_move = CrossRegionMove::Allow;
    let outcome = piston_move(
        &mut world,
        &PistonMoveRequest::push(BlockPos::new(510, 64, 0), Direction::East),
        &allow,
    );
    assert!(matches!(
        outcome,
        MoveOutcome::Refused(MoveRefusal::UnloadedDestination {
            region: RegionId(1)
        })
    ));
    assert_eq!(
        world.block_entity(source).unwrap().to_bytes(),
        before.to_bytes()
    );

    let mut cancel = rules();
    cancel.cross_region_move = CrossRegionMove::Cancel;
    let outcome = piston_move(
        &mut world,
        &PistonMoveRequest::push(BlockPos::new(510, 64, 0), Direction::East),
        &cancel,
    );
    assert!(matches!(
        outcome,
        MoveOutcome::Refused(MoveRefusal::CrossRegionDenied {
            source_region: RegionId(0),
            destination: RegionId(1),
        })
    ));
    assert_eq!(world.entity_count(), 1);
    assert_eq!(world.block(source), BlockKind::Chest);
}

#[test]
fn deferred_move_applies_on_the_target_region_tick_without_blocking_source() {
    use horizon_region::{Scheduler, TaskPriority};

    let mut initial = world(&[0, 1]);
    let source = BlockPos::new(511, 64, 0);
    let destination = BlockPos::new(512, 64, 0);
    let before = chest(source, vec![fancy_item(0), fancy_item(4)]);
    initial.insert_container(source, before.clone());
    let world = Arc::new(Mutex::new(initial));
    let mut rules = rules();
    rules.cross_region_move = CrossRegionMove::Defer;
    let rules = Arc::new(rules);
    let scheduler = Scheduler::new([RegionId(0), RegionId(1)], 64);

    let source_world = Arc::clone(&world);
    let source_rules = Arc::clone(&rules);
    scheduler
        .post(RegionId(0), 0, TaskPriority::Normal, move |ctx| {
            let pending = {
                let mut world = source_world.lock().unwrap();
                match piston_move(
                    &mut *world,
                    &PistonMoveRequest::push(BlockPos::new(510, 64, 0), Direction::East),
                    &source_rules,
                ) {
                    MoveOutcome::Deferred(pending) => *pending,
                    other => panic!("expected defer, got {other:?}"),
                }
            };
            let target_world = Arc::clone(&source_world);
            let target_rules = Arc::clone(&source_rules);
            ctx.post(RegionId(1), 0, TaskPriority::Normal, move |_| {
                let mut world = target_world.lock().unwrap();
                let outcome = apply_deferred(&mut *world, pending, &target_rules);
                assert!(outcome.receipt().is_some(), "deferred move applies");
            })
            .unwrap();
        })
        .unwrap();

    scheduler.run_tick(RegionId(0));
    {
        let world = world.lock().unwrap();
        assert_eq!(
            world.block(source),
            BlockKind::Chest,
            "source tick must not move it"
        );
        assert!(world.block_entity(destination).is_none());
        assert_eq!(world.chest_count(), 1);
    }
    scheduler.run_tick(RegionId(1));
    {
        let world = world.lock().unwrap();
        assert_eq!(world.block(source), BlockKind::Air);
        assert_eq!(world.chest_count(), 1, "never zero, never two");
        assert_preserved(
            &before,
            world.block_entity(destination).unwrap(),
            destination,
        );
    }
}

#[test]
fn neighbours_are_notified_in_vanilla_expansion_order() {
    let mut world = world(&[0]);
    let source = BlockPos::new(1, 64, 0);
    let destination = BlockPos::new(2, 64, 0);
    world.insert_container(source, chest(source, vec![fancy_item(0)]));
    let receipt = piston_move(
        &mut world,
        &PistonMoveRequest::push(BlockPos::new(0, 64, 0), Direction::East),
        &rules(),
    )
    .receipt()
    .expect("moved")
    .clone();

    assert_eq!(receipt.notified.len(), 12);
    for (index, direction) in Direction::EXPANSION_ORDER.into_iter().enumerate() {
        assert_eq!(receipt.notified[index], (source, direction));
        assert_eq!(receipt.notified[6 + index], (destination, direction));
    }
    assert_eq!(world.notifications(), receipt.notified.as_slice());
}

#[test]
fn no_block_entity_leak_after_100_pushes_in_one_tick() {
    let mut world = world(&[0]);
    let mut expected = Vec::new();
    for index in 0..100 {
        let source = BlockPos::new(1 + index * 4, 64, 0);
        let before = chest(source, vec![fancy_item(0)]);
        world.insert_container(source, before.clone());
        expected.push((source, before));
    }
    for (source, _) in &expected {
        let outcome = piston_move(
            &mut world,
            &PistonMoveRequest::push(source.offset_by(-1, 0, 0), Direction::East),
            &rules(),
        );
        assert!(outcome.receipt().is_some(), "push {source} failed");
    }

    assert_eq!(world.entity_count(), 100, "exactly one entity per chest");
    assert_eq!(world.chest_count(), 100);
    for (source, before) in &expected {
        let destination = BlockPos::new(source.x + 1, 64, 0);
        assert_eq!(world.block(*source), BlockKind::Air);
        assert!(world.block_entity(*source).is_none(), "orphan at {source}");
        assert_preserved(
            before,
            world.block_entity(destination).unwrap(),
            destination,
        );
    }
}

#[test]
fn pull_direction_moves_toward_the_piston() {
    let mut world = world(&[0]);
    let source = BlockPos::new(3, 64, 0);
    let destination = BlockPos::new(2, 64, 0);
    let before = chest(source, vec![fancy_item(0)]);
    world.insert_container(source, before.clone());
    let mut rules = rules();
    rules.sticky_pull = true;
    let receipt = piston_move(
        &mut world,
        &PistonMoveRequest {
            piston_pos: BlockPos::new(1, 64, 0),
            direction: Direction::East,
            action: PistonAction::Pull,
        },
        &rules,
    )
    .receipt()
    .expect("pull moves toward the piston")
    .clone();
    assert_eq!(receipt.chain_len, 1);
    assert_eq!(world.block(source), BlockKind::Air);
    assert_preserved(
        &before,
        world.block_entity(destination).unwrap(),
        destination,
    );
}
