mod common;

use common::*;
use horizon_core::BlockPos;
use horizon_gameplay::{apply_leaf_decay, plan_leaf_decay};

#[test]
fn leaves_within_seven_of_a_remaining_log_persist_and_far_leaves_decay() {
    let mut world = world(&[0]);
    // Broken log at x=0, remaining log at x=12, leaves x=1..=11.
    world.set(BlockPos::new(0, 64, 0), "minecraft:oak_log");
    world.set(BlockPos::new(12, 64, 0), "minecraft:oak_log");
    for x in 1..=11 {
        world.set(BlockPos::new(x, 64, 0), "minecraft:oak_leaves");
    }
    world.remove(BlockPos::new(0, 64, 0));
    world.set_tick(100);

    let mut cfg = leaf();
    cfg.decay_delay_ticks = 3;
    let plan = plan_leaf_decay(&world, BlockPos::new(0, 64, 0), &cfg);
    assert_eq!(plan.region, horizon_core::RegionId(0));
    assert_eq!(plan.at_tick, 103);
    // Leaves 5..=11 are within 7 of the log at 12; leaves 1..=4 are not.
    assert_eq!(
        plan.leaves,
        (1..=4).map(|x| BlockPos::new(x, 64, 0)).collect::<Vec<_>>()
    );

    // Nothing happens before the delay.
    assert_eq!(apply_leaf_decay(&mut world, &plan), 0);
    assert_eq!(world.count("minecraft:oak_leaves"), 11);

    world.set_tick(103);
    assert_eq!(apply_leaf_decay(&mut world, &plan), 4);
    assert_eq!(world.count("minecraft:oak_leaves"), 7);
    for x in 5..=11 {
        assert_eq!(
            world.get(BlockPos::new(x, 64, 0)),
            Some("minecraft:oak_leaves"),
            "leaf at {x} should persist"
        );
    }
}

#[test]
fn player_placed_leaves_never_decay() {
    let mut world = world(&[0]);
    world.set_player_placed_block(BlockPos::new(1, 64, 0), "minecraft:oak_leaves");
    world.set(BlockPos::new(2, 64, 0), "minecraft:oak_leaves");
    let plan = plan_leaf_decay(&world, BlockPos::new(0, 64, 0), &leaf());
    assert_eq!(plan.leaves, vec![BlockPos::new(2, 64, 0)]);
    world.set_tick(plan.at_tick);
    assert_eq!(apply_leaf_decay(&mut world, &plan), 1);
    assert_eq!(
        world.get(BlockPos::new(1, 64, 0)),
        Some("minecraft:oak_leaves")
    );
}

#[test]
fn disabled_leaf_decay_plans_nothing() {
    let mut world = world(&[0]);
    world.set(BlockPos::new(1, 64, 0), "minecraft:oak_leaves");
    let mut cfg = leaf();
    cfg.enabled = false;
    let plan = plan_leaf_decay(&world, BlockPos::new(0, 64, 0), &cfg);
    assert!(plan.is_empty());
    assert_eq!(apply_leaf_decay(&mut world, &plan), 0);
}

#[test]
fn leaf_search_stops_at_the_region_boundary() {
    let mut world = world(&[0, 1]);
    // Broken log at x=510 (region 0), leaves at 511 (region 0) and 512 (region 1).
    world.set(BlockPos::new(511, 64, 0), "minecraft:oak_leaves");
    world.set(BlockPos::new(512, 64, 0), "minecraft:oak_leaves");
    let plan = plan_leaf_decay(&world, BlockPos::new(510, 64, 0), &leaf());
    assert_eq!(plan.region, horizon_core::RegionId(0));
    assert_eq!(plan.leaves, vec![BlockPos::new(511, 64, 0)]);
    world.set_tick(plan.at_tick);
    assert_eq!(apply_leaf_decay(&mut world, &plan), 1);
    assert_eq!(
        world.get(BlockPos::new(512, 64, 0)),
        Some("minecraft:oak_leaves"),
        "other region untouched"
    );
}
