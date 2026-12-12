mod common;

use common::*;
use horizon_automation::{ChestRole, RoutingMode, StorageNetwork};
use horizon_core::{BlockPos, RegionId};

#[test]
fn auto_routing_prefers_sorting_then_input_then_misc() {
    let mut settings = storage();
    settings.chest_slots = 1;
    settings.max_stack = 1;
    let mut network = StorageNetwork::new("routing", settings);
    let input = network
        .link_chest(BlockPos::new(0, 64, 0), RegionId(0), ChestRole::Input, [])
        .unwrap();
    let sorting = network
        .link_chest(
            BlockPos::new(1, 64, 0),
            RegionId(0),
            ChestRole::Sorting,
            ["minecraft:iron_ingot".to_string()],
        )
        .unwrap();
    let misc = network
        .link_chest(BlockPos::new(2, 64, 0), RegionId(0), ChestRole::Misc, [])
        .unwrap();

    let iron = network
        .insert(item("minecraft:iron_ingot", 1), RoutingMode::Auto)
        .unwrap();
    assert_eq!(iron.chests, vec![sorting]);

    let diamond = network
        .insert(item("minecraft:diamond", 1), RoutingMode::Auto)
        .unwrap();
    assert_eq!(diamond.chests, vec![input]);

    let diamond2 = network
        .insert(item("minecraft:diamond", 1), RoutingMode::Auto)
        .unwrap();
    assert_eq!(diamond2.chests, vec![misc]);

    let full = network
        .insert(item("minecraft:diamond", 1), RoutingMode::Auto)
        .unwrap();
    assert_eq!(full.inserted, 0);
    assert_eq!(full.remaining, 1);
    assert_eq!(
        network.chest(misc).unwrap().slots[0]
            .as_ref()
            .unwrap()
            .count,
        1
    );
}

#[test]
fn explicit_modes_and_disabled_sorting_fall_back() {
    let mut settings = storage();
    settings.chest_slots = 2;
    settings.max_stack = 1;
    settings.sorting_enabled = false;
    settings.misc_fallback = false;
    let mut network = StorageNetwork::new("routing2", settings);
    let input = network
        .link_chest(BlockPos::new(0, 64, 0), RegionId(0), ChestRole::Input, [])
        .unwrap();
    let sorting = network
        .link_chest(
            BlockPos::new(1, 64, 0),
            RegionId(0),
            ChestRole::Sorting,
            ["minecraft:iron_ingot".to_string()],
        )
        .unwrap();

    // Sorting is disabled, so an auto insert ignores the filtered chest.
    let iron = network
        .insert(item("minecraft:iron_ingot", 1), RoutingMode::Auto)
        .unwrap();
    assert_eq!(iron.chests, vec![input]);
    // Explicit sorting mode still refuses when the feature is off.
    let explicit = network
        .insert(item("minecraft:iron_ingot", 1), RoutingMode::Sorting)
        .unwrap();
    assert_eq!(explicit.inserted, 0);
    assert_eq!(
        network
            .chest(sorting)
            .unwrap()
            .slots
            .iter()
            .flatten()
            .count(),
        0
    );

    // Explicit input routing only uses input chests.
    let stone = network
        .insert(item("minecraft:stone", 1), RoutingMode::Misc)
        .unwrap();
    assert_eq!(stone.inserted, 0, "misc fallback is disabled");
}

#[test]
fn chest_limits_are_enforced() {
    let mut settings = storage();
    settings.max_chests_per_network = 1;
    let mut network = StorageNetwork::new("limit", settings);
    network
        .link_chest(BlockPos::new(0, 64, 0), RegionId(0), ChestRole::Input, [])
        .unwrap();
    assert!(matches!(
        network.link_chest(BlockPos::new(1, 64, 0), RegionId(0), ChestRole::Input, []),
        Err(horizon_automation::NetworkError::MaxChests { max: 1 })
    ));
}
