mod common;

use common::*;
use horizon_core::config::{ObfuscationMode, OreObfuscationSettings};
use horizon_core::BlockPos;
use horizon_ops::{encode_section, ChunkWorld, EncodedSection, TestChunkWorld};

fn encoded_block(section: &EncodedSection, x: usize, y: usize, z: usize) -> &str {
    let index = y * 256 + z * 16 + x;
    &section.palette[section.indices[index] as usize]
}

fn reference(
    world: &impl ChunkWorld,
    pos: BlockPos,
    cfg: &OreObfuscationSettings,
) -> Option<String> {
    let original = world.block(pos)?;
    if !cfg.enabled || !cfg.hidden_blocks.iter().any(|id| id == original) {
        return Some(original.to_string());
    }
    let hide = match cfg.mode {
        ObfuscationMode::Cave => {
            let radius = i32::from(cfg.cave_radius);
            let mut exposed = false;
            if radius == 0 {
                for (dx, dy, dz) in [
                    (1, 0, 0),
                    (-1, 0, 0),
                    (0, 1, 0),
                    (0, -1, 0),
                    (0, 0, 1),
                    (0, 0, -1),
                ] {
                    if world
                        .block(pos.offset_by(dx, dy, dz))
                        .map_or(true, |id| id.ends_with("air"))
                    {
                        exposed = true;
                    }
                }
            } else {
                'outer: for dy in -radius..=radius {
                    for dz in -radius..=radius {
                        for dx in -radius..=radius {
                            if dx == 0 && dy == 0 && dz == 0 {
                                continue;
                            }
                            if world
                                .block(pos.offset_by(dx, dy, dz))
                                .map_or(true, |id| id.ends_with("air"))
                            {
                                exposed = true;
                                break 'outer;
                            }
                        }
                    }
                }
            }
            !exposed
        }
        ObfuscationMode::Light => world.light(pos) < cfg.light_threshold,
    };
    if hide {
        None
    } else {
        Some(original.to_string())
    }
}

#[test]
fn encoder_matches_the_reference_for_cave_and_light_corpora() {
    for mode in [ObfuscationMode::Cave, ObfuscationMode::Light] {
        let mut world = TestChunkWorld::new();
        let origin = BlockPos::new(16, 32, 16);
        for x in 0..16 {
            for y in 0..16 {
                for z in 0..16 {
                    let pos = origin.offset_by(x, y, z);
                    let id = match (x * 7 + y * 3 + z) % 11 {
                        0 => "minecraft:diamond_ore",
                        1 => "minecraft:iron_ore",
                        2 => "minecraft:air",
                        _ => "minecraft:stone",
                    };
                    world.set_block(pos, id);
                    world.set_light(pos, ((x + y + z) % 16) as u8);
                }
            }
        }
        let mut cfg = obfuscation();
        cfg.mode = mode;
        let section = encode_section(&world, origin, &cfg);
        for x in 0..16 {
            for y in 0..16 {
                for z in 0..16 {
                    let pos = origin.offset_by(x, y, z);
                    let actual = encoded_block(&section, x as usize, y as usize, z as usize);
                    match reference(&world, pos, &cfg) {
                        Some(expected) => assert_eq!(actual, expected, "{pos}"),
                        None => {
                            assert_ne!(actual, world.block_at(pos).unwrap(), "{pos}");
                            assert!(cfg.replacements.iter().any(|r| r == actual), "{pos}");
                        }
                    }
                }
            }
        }
        assert_eq!(
            section.packet_bytes(),
            encode_section(&world, origin, &cfg).packet_bytes(),
            "packet bytes are deterministic"
        );
        for index in &section.indices {
            assert!((*index as usize) < section.palette.len());
        }
    }
}

#[test]
fn hidden_palette_does_not_leak_unexposed_ores() {
    let mut world = TestChunkWorld::new();
    let origin = BlockPos::new(0, 0, 0);
    for x in 0..16 {
        for y in 0..16 {
            for z in 0..16 {
                world.set_block(origin.offset_by(x, y, z), "minecraft:stone");
            }
        }
    }
    world.set_block(origin.offset_by(3, 3, 3), "minecraft:ancient_debris");
    let section = encode_section(&world, origin, &obfuscation());
    assert!(!section
        .palette
        .iter()
        .any(|id| id == "minecraft:ancient_debris"));
    assert_eq!(section.obfuscated, 1);
}
