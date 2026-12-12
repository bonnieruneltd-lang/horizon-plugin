mod common;

use common::*;
use horizon_core::BlockPos;
use horizon_core::RegionId;
use horizon_gameplay::{vein_mine, PlayerSession, TestWorld, VeinError};

#[test]
fn two_players_in_different_regions_are_fully_isolated() {
    let mut world = world(&[0, 1]);
    let left = BlockPos::new(0, 64, 0);
    let right = BlockPos::new(512, 64, 0);
    world.set(left, "minecraft:coal_ore");
    world.set(right, "minecraft:coal_ore");

    let mut alice = player("alice", 0, "horizon.veinminer");
    let mut bob = player("bob", 1, "horizon.veinminer");
    bob.vein_miner_enabled = false;

    // Alice mines region 0.
    let result = vein_mine(&mut world, left, &mut alice, &vein()).unwrap();
    assert_eq!(result.blocks, vec![left]);
    assert_eq!(world.get(left), None);
    assert_eq!(world.get(right), Some("minecraft:coal_ore"));

    // Bob's toggle is his own state; Alice's preference did not leak.
    assert!(matches!(
        vein_mine(&mut world, right, &mut bob, &vein()),
        Err(VeinError::ToggledOff)
    ));
    assert_eq!(world.get(right), Some("minecraft:coal_ore"));

    bob.vein_miner_enabled = true;
    let result = vein_mine(&mut world, right, &mut bob, &vein()).unwrap();
    assert_eq!(result.blocks, vec![right]);
    assert_eq!(world.get(right), None);
    assert!(alice.vein_miner_enabled, "Bob's toggle did not touch Alice");
}

#[test]
fn concurrent_regions_have_no_shared_mutable_state() {
    fn run(region: u32, x: i32) -> (usize, bool) {
        let mut world = TestWorld::new(8);
        world.load_region(RegionId(region));
        let origin = BlockPos::new(x, 64, 0);
        world.set(origin, "minecraft:coal_ore");
        world.set(BlockPos::new(x, 65, 0), "minecraft:coal_ore");
        let mut player = PlayerSession::new(format!("p{region}"), RegionId(region))
            .with_permission("horizon.veinminer")
            .with_tool("minecraft:diamond_pickaxe", 10);
        let result = vein_mine(&mut world, origin, &mut player, &vein()).unwrap();
        (
            result.blocks.len(),
            world.get(BlockPos::new(x, 65, 0)).is_none(),
        )
    }

    let left = std::thread::spawn(|| run(0, 0));
    let right = std::thread::spawn(|| run(1, 512));
    let (left_blocks, left_cleared) = left.join().unwrap();
    let (right_blocks, right_cleared) = right.join().unwrap();
    assert_eq!(left_blocks, 2);
    assert_eq!(right_blocks, 2);
    assert!(left_cleared && right_cleared);
}

#[test]
fn tree_and_leaf_operations_do_not_cross_the_boundary() {
    let mut world = world(&[0, 1]);
    let base = BlockPos::new(511, 64, 0);
    world.set(base, "minecraft:oak_log");
    world.set(BlockPos::new(512, 64, 0), "minecraft:oak_log");
    let mut player = player("alice", 0, "horizon.treefelling");
    let result = horizon_gameplay::fell_tree(&mut world, base, &mut player, &fell()).unwrap();
    assert_eq!(result.logs, vec![base]);
    assert_eq!(
        world.get(BlockPos::new(512, 64, 0)),
        Some("minecraft:oak_log")
    );

    let mut leaves = common::world(&[0, 1]);
    leaves.set(BlockPos::new(511, 64, 0), "minecraft:oak_leaves");
    leaves.set(BlockPos::new(512, 64, 0), "minecraft:oak_leaves");
    let plan = horizon_gameplay::plan_leaf_decay(&leaves, BlockPos::new(510, 64, 0), &leaf());
    assert_eq!(plan.leaves, vec![BlockPos::new(511, 64, 0)]);
}
