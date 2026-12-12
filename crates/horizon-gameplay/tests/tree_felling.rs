mod common;

use common::*;
use horizon_core::{BlockPos, RegionId};
use horizon_gameplay::{fell_tree, FellError, PlayerSession, TestWorld};

fn oak_tree(world: &mut TestWorld, base: BlockPos) {
    for dy in 0..5 {
        world.set(base.offset_by(0, dy, 0), "minecraft:oak_log");
    }
    world.set(base.offset_by(1, 2, 0), "minecraft:oak_log");
    world.set(base.offset_by(1, 3, 0), "minecraft:oak_log");
}

#[test]
fn connected_tree_is_felled_and_replanted() {
    let mut world = world(&[0]);
    let base = BlockPos::new(0, 64, 0);
    oak_tree(&mut world, base);
    let mut player = player("alice", 0, "horizon.treefelling");
    let result = fell_tree(&mut world, base, &mut player, &fell()).expect("tree felled");

    assert_eq!(result.logs.len(), 7);
    assert_eq!(result.durability_used, 7);
    assert_eq!(player.durability(), Some(993));
    assert_eq!(world.count("minecraft:oak_log"), 0);
    assert_eq!(result.sapling, Some(base));
    assert_eq!(world.get(base), Some("minecraft:oak_sapling"));
}

#[test]
fn max_logs_and_durability_cap_the_fell() {
    let mut world = world(&[0]);
    let base = BlockPos::new(0, 64, 0);
    oak_tree(&mut world, base);

    let mut cfg = fell();
    cfg.max_logs = 3;
    let mut player = player("alice", 0, "horizon.treefelling");
    let result = fell_tree(&mut world, base, &mut player, &cfg).unwrap();
    assert_eq!(result.logs.len(), 3);
    assert_eq!(world.count("minecraft:oak_log"), 4);
    // The lowest three logs are felled, so the sapling goes at the base.
    assert_eq!(result.sapling, Some(base));

    let mut short =
        common::player("bob", 0, "horizon.treefelling").with_tool("minecraft:iron_axe", 2);
    let mut world2 = common::world(&[0]);
    oak_tree(&mut world2, base);
    let result = fell_tree(&mut world2, base, &mut short, &fell()).unwrap();
    assert_eq!(result.logs.len(), 2);
    assert_eq!(short.durability(), Some(0));
}

#[test]
fn player_placed_logs_are_protected_but_traversal_continues() {
    let mut world = world(&[0]);
    let base = BlockPos::new(0, 64, 0);
    oak_tree(&mut world, base);
    let protected = base.offset_by(1, 2, 0);
    world.set_player_placed_block(protected, "minecraft:oak_log");
    let mut player = player("alice", 0, "horizon.treefelling");
    let result = fell_tree(&mut world, base, &mut player, &fell()).unwrap();

    assert!(result.protected.contains(&protected));
    assert!(!result.logs.contains(&protected));
    assert_eq!(world.get(protected), Some("minecraft:oak_log"));
    assert_eq!(result.logs.len(), 6);
    assert_eq!(world.count("minecraft:oak_log"), 1);

    let mut cfg = fell();
    cfg.protect_player_placed = false;
    let mut world2 = common::world(&[0]);
    oak_tree(&mut world2, base);
    world2.set_player_placed_block(protected, "minecraft:oak_log");
    let result = fell_tree(&mut world2, base, &mut player, &cfg).unwrap();
    assert_eq!(result.logs.len(), 7);
    assert_eq!(world2.count("minecraft:oak_log"), 0);
}

#[test]
fn permission_disabled_and_non_log_inputs_are_refused() {
    let mut world = world(&[0]);
    let base = BlockPos::new(0, 64, 0);
    oak_tree(&mut world, base);
    let mut no_permission = PlayerSession::new("bob", RegionId(0));
    assert!(matches!(
        fell_tree(&mut world, base, &mut no_permission, &fell()),
        Err(FellError::NoPermission)
    ));

    let mut disabled = fell();
    disabled.enabled = false;
    let mut player = player("alice", 0, "horizon.treefelling");
    assert!(matches!(
        fell_tree(&mut world, base, &mut player, &disabled),
        Err(FellError::Disabled)
    ));

    world.set(base, "minecraft:oak_leaves");
    assert!(matches!(
        fell_tree(&mut world, base, &mut player, &fell()),
        Err(FellError::NotALog)
    ));
    assert_eq!(world.count("minecraft:oak_log"), 6);
}

#[test]
fn replant_can_be_disabled_and_unknown_logs_have_no_sapling() {
    let mut world = world(&[0]);
    let base = BlockPos::new(0, 64, 0);
    oak_tree(&mut world, base);
    let mut cfg = fell();
    cfg.auto_replant = false;
    let mut player = player("alice", 0, "horizon.treefelling");
    let result = fell_tree(&mut world, base, &mut player, &cfg).unwrap();
    assert_eq!(result.sapling, None);
    assert_eq!(world.get(base), None);

    let mut modded = common::world(&[0]);
    modded.set(base, "minecraft:modded_log");
    let result = fell_tree(&mut modded, base, &mut player, &fell()).unwrap();
    assert_eq!(result.logs, vec![base]);
    assert_eq!(result.sapling, None);
}

#[test]
fn tree_search_stops_at_the_region_boundary() {
    let mut world = world(&[0, 1]);
    let base = BlockPos::new(511, 64, 0);
    world.set(base, "minecraft:oak_log");
    world.set(BlockPos::new(512, 64, 0), "minecraft:oak_log");
    let mut player = player("alice", 0, "horizon.treefelling");
    let result = fell_tree(&mut world, base, &mut player, &fell()).unwrap();
    assert_eq!(result.logs, vec![base]);
    assert_eq!(
        world.get(BlockPos::new(512, 64, 0)),
        Some("minecraft:oak_log")
    );
}
