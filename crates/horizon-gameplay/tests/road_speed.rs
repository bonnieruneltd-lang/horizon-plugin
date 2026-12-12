mod common;

use common::*;
use horizon_core::BlockPos;
use horizon_gameplay::{foot_speed_percent, mount_speed_percent};

#[test]
fn mounted_speed_uses_the_block_under_the_mount() {
    let mut world = world(&[0]);
    let mount = BlockPos::new(0, 64, 0);
    let ground = BlockPos::new(0, 63, 0);
    world.set(ground, "minecraft:gold_block");

    assert_eq!(mount_speed_percent(&world, mount, true, &roads()), 135);
    assert_eq!(mount_speed_percent(&world, mount, false, &roads()), 100);
    world.set(ground, "minecraft:stone");
    assert_eq!(mount_speed_percent(&world, mount, true, &roads()), 100);
}

#[test]
fn foot_speed_is_unchanged_unless_explicitly_enabled() {
    let mut world = world(&[0]);
    let feet = BlockPos::new(0, 64, 0);
    world.set(BlockPos::new(0, 63, 0), "minecraft:blue_ice");

    assert_eq!(foot_speed_percent(&world, feet, &roads()), 100);
    let mut cfg = roads();
    cfg.apply_to_foot = true;
    assert_eq!(foot_speed_percent(&world, feet, &cfg), 200);
}

#[test]
fn speed_is_clamped_and_disabled_config_is_neutral() {
    let mut world = world(&[0]);
    let mount = BlockPos::new(0, 64, 0);
    world.set(BlockPos::new(0, 63, 0), "minecraft:blue_ice");
    let mut cfg = roads();
    cfg.max_speed_percent = 120;
    assert_eq!(mount_speed_percent(&world, mount, true, &cfg), 120);

    cfg.enabled = false;
    assert_eq!(mount_speed_percent(&world, mount, true, &cfg), 100);
}
