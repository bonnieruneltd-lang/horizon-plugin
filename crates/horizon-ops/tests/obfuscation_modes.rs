mod common;

use common::*;
use horizon_core::BlockPos;
use horizon_ops::{encode_section, EncodedSection, TestChunkWorld};

fn encoded_block(section: &EncodedSection, x: usize, y: usize, z: usize) -> &str {
    let index = y * 256 + z * 16 + x;
    &section.palette[section.indices[index] as usize]
}

#[test]
fn cave_mode_hides_unexposed_ores_and_keeps_air_exposed_ores() {
    let mut world = TestChunkWorld::new();
    let origin = BlockPos::new(0, 64, 0);
    for dy in -1..=1 {
        for dz in -1..=1 {
            for dx in -1..=1 {
                world.set_block(origin.offset_by(2 + dx, 1 + dy, 2 + dz), "minecraft:stone");
            }
        }
    }
    world.set_block(origin.offset_by(2, 1, 2), "minecraft:diamond_ore");
    world.set_block(origin.offset_by(8, 1, 8), "minecraft:diamond_ore");
    let cfg = obfuscation();
    let section = encode_section(&world, origin, &cfg);

    assert_eq!(section.indices.len(), 4096);
    let hidden = encoded_block(&section, 2, 1, 2);
    assert_ne!(hidden, "minecraft:diamond_ore");
    assert!(cfg
        .replacements
        .iter()
        .any(|replacement| replacement == hidden));
    assert_eq!(encoded_block(&section, 8, 1, 8), "minecraft:diamond_ore");
    assert_eq!(section.obfuscated, 1);
    assert_eq!(
        world.block_at(origin.offset_by(2, 1, 2)),
        Some("minecraft:diamond_ore"),
        "world blocks are never mutated"
    );
}

#[test]
fn light_mode_uses_the_packet_light_threshold() {
    let mut world = TestChunkWorld::new();
    let origin = BlockPos::new(0, 64, 0);
    world.set_block(origin.offset_by(1, 1, 1), "minecraft:iron_ore");
    world.set_light(origin.offset_by(1, 1, 1), 3);
    world.set_block(origin.offset_by(2, 1, 1), "minecraft:iron_ore");
    world.set_light(origin.offset_by(2, 1, 1), 12);
    let mut cfg = obfuscation();
    cfg.mode = horizon_core::config::ObfuscationMode::Light;
    let section = encode_section(&world, origin, &cfg);

    let dark = encoded_block(&section, 1, 1, 1);
    assert_ne!(dark, "minecraft:iron_ore");
    assert_eq!(encoded_block(&section, 2, 1, 1), "minecraft:iron_ore");
    assert_eq!(section.obfuscated, 1);
    assert_eq!(
        world.block_at(origin.offset_by(1, 1, 1)),
        Some("minecraft:iron_ore")
    );
}

#[test]
fn cave_radius_controls_exposure_distance() {
    let mut world = TestChunkWorld::new();
    let origin = BlockPos::new(0, 0, 0);
    for dx in -4..=4 {
        for dy in -4..=4 {
            for dz in -4..=4 {
                world.set_block(origin.offset_by(4 + dx, 4 + dy, 4 + dz), "minecraft:stone");
            }
        }
    }
    world.set_block(origin.offset_by(4, 4, 4), "minecraft:gold_ore");
    world.set_block(origin.offset_by(4, 4, 6), "minecraft:air");
    let mut cfg = obfuscation();
    cfg.cave_radius = 1;
    let section = encode_section(&world, origin, &cfg);
    assert_ne!(encoded_block(&section, 4, 4, 4), "minecraft:gold_ore");

    cfg.cave_radius = 3;
    let section = encode_section(&world, origin, &cfg);
    assert_eq!(encoded_block(&section, 4, 4, 4), "minecraft:gold_ore");
}

#[test]
fn disabled_obfuscation_and_invalid_replacements_are_safe() {
    let mut world = TestChunkWorld::new();
    let origin = BlockPos::new(0, 0, 0);
    for dy in -1..=1 {
        for dz in -1..=1 {
            for dx in -1..=1 {
                world.set_block(origin.offset_by(1 + dx, 1 + dy, 1 + dz), "minecraft:stone");
            }
        }
    }
    world.set_block(origin.offset_by(1, 1, 1), "minecraft:coal_ore");
    let mut cfg = obfuscation();
    cfg.enabled = false;
    let section = encode_section(&world, origin, &cfg);
    assert_eq!(encoded_block(&section, 1, 1, 1), "minecraft:coal_ore");
    assert_eq!(section.obfuscated, 0);

    let mut cfg = obfuscation();
    cfg.replacements.clear();
    let section = encode_section(&world, origin, &cfg);
    assert_eq!(encoded_block(&section, 1, 1, 1), "minecraft:stone");
}
