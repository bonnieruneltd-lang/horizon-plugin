mod common;

use common::*;
use horizon_core::{BlockPos, RegionId};
use horizon_gameplay::{vein_mine, PlayerSession, VeinError};

fn cube(world: &mut horizon_gameplay::TestWorld, origin: BlockPos, size: i32) {
    for dx in 0..size {
        for dy in 0..size {
            for dz in 0..size {
                world.set(origin.offset_by(dx, dy, dz), "minecraft:deepslate_coal_ore");
            }
        }
    }
}

#[test]
fn connected_vein_is_mined_and_items_are_left_to_the_loot_system() {
    let mut world = world(&[0]);
    let origin = BlockPos::new(0, 64, 0);
    cube(&mut world, origin, 3);
    let mut player = player("alice", 0, "horizon.veinminer");
    let result = vein_mine(&mut world, origin, &mut player, &vein()).expect("vein mined");

    assert_eq!(result.group, "coal");
    assert_eq!(result.blocks.len(), 27);
    assert_eq!(result.durability_used, 27);
    assert_eq!(player.durability(), Some(973));
    assert_eq!(world.count("minecraft:deepslate_coal_ore"), 0);
    assert!(result.blocks.contains(&origin));
    assert!(result.blocks.contains(&BlockPos::new(2, 66, 2)));
}

#[test]
fn per_group_cap_and_durability_cap_limit_the_vein() {
    let mut world = world(&[0]);
    let origin = BlockPos::new(0, 64, 0);
    cube(&mut world, origin, 3);

    let mut cfg = vein();
    cfg.groups.get_mut("coal").unwrap().max_blocks = Some(5);
    let mut player = player("alice", 0, "horizon.veinminer");
    let result = vein_mine(&mut world, origin, &mut player, &cfg).unwrap();
    assert_eq!(result.blocks.len(), 5);
    assert_eq!(world.count("minecraft:deepslate_coal_ore"), 22);

    let mut short_world = common::world(&[0]);
    cube(&mut short_world, origin, 3);
    let mut short_tool =
        common::player("bob", 0, "horizon.veinminer").with_tool("minecraft:iron_pickaxe", 3);
    let result = vein_mine(&mut short_world, origin, &mut short_tool, &vein()).unwrap();
    assert_eq!(result.blocks.len(), 3);
    assert_eq!(short_tool.durability(), Some(0));
}

#[test]
fn toggle_permission_and_group_matching_are_enforced() {
    let mut world = world(&[0]);
    let origin = BlockPos::new(0, 64, 0);
    cube(&mut world, origin, 2);

    let mut toggled_off = player("alice", 0, "horizon.veinminer");
    toggled_off.vein_miner_enabled = false;
    assert!(matches!(
        vein_mine(&mut world, origin, &mut toggled_off, &vein()),
        Err(VeinError::ToggledOff)
    ));
    assert_eq!(world.count("minecraft:deepslate_coal_ore"), 8);

    let mut no_permission = PlayerSession::new("bob", RegionId(0));
    assert!(matches!(
        vein_mine(&mut world, origin, &mut no_permission, &vein()),
        Err(VeinError::NoPermission)
    ));
    assert_eq!(world.count("minecraft:deepslate_coal_ore"), 8);

    let mut player = player("carol", 0, "horizon.veinminer");
    world.set(origin, "minecraft:stone");
    assert!(matches!(
        vein_mine(&mut world, origin, &mut player, &vein()),
        Err(VeinError::NotVein)
    ));

    let mut disabled = vein();
    disabled.enabled = false;
    world.set(origin, "minecraft:coal_ore");
    assert!(matches!(
        vein_mine(&mut world, origin, &mut player, &disabled),
        Err(VeinError::Disabled)
    ));
}

#[test]
fn diagonal_blocks_are_not_part_of_the_vein() {
    let mut world = world(&[0]);
    let origin = BlockPos::new(0, 64, 0);
    world.set(origin, "minecraft:coal_ore");
    world.set(BlockPos::new(1, 65, 0), "minecraft:coal_ore");
    let mut player = player("alice", 0, "horizon.veinminer");
    let result = vein_mine(&mut world, origin, &mut player, &vein()).unwrap();
    assert_eq!(result.blocks.len(), 1);
    assert_eq!(world.count("minecraft:coal_ore"), 1);
}

#[test]
fn vein_search_stops_at_the_region_boundary() {
    let mut world = world(&[0, 1]);
    let origin = BlockPos::new(511, 64, 0);
    world.set(origin, "minecraft:coal_ore");
    world.set(BlockPos::new(512, 64, 0), "minecraft:coal_ore");
    let mut player = player("alice", 0, "horizon.veinminer");
    let result = vein_mine(&mut world, origin, &mut player, &vein()).unwrap();
    assert_eq!(result.blocks, vec![origin]);
    assert_eq!(
        world.get(BlockPos::new(512, 64, 0)),
        Some("minecraft:coal_ore")
    );
}
