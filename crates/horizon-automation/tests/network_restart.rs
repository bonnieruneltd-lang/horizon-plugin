mod common;

use common::*;
use horizon_automation::{ChestRole, RoutingMode, StorageNetwork, NETWORK_VERSION};
use horizon_core::{BlockPos, RegionId};

#[test]
fn network_survives_atomic_save_and_reload() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("network.json");
    let mut network = network();
    for index in 0..5i32 {
        network
            .link_chest(
                BlockPos::new(index, 64, 0),
                RegionId(0),
                if index == 4 {
                    ChestRole::Misc
                } else {
                    ChestRole::Input
                },
                [],
            )
            .unwrap();
    }
    network
        .insert(item("minecraft:diamond", 100), RoutingMode::Auto)
        .unwrap();
    let tagged =
        horizon_automation::NetworkItem::new("minecraft:diamond_sword", 1).with_nbt_hex("0a000000");
    network.insert(tagged, RoutingMode::Auto).unwrap();
    network.save(&path).unwrap();

    let mut loaded = StorageNetwork::load(&path, storage()).unwrap();
    assert_eq!(loaded.len(), 5);
    assert_eq!(loaded.total_items(), network.total_items());
    assert_eq!(loaded.terminal_list(), network.terminal_list());
    assert_eq!(loaded.snapshot().chests, network.snapshot().chests);

    let outcome = loaded
        .insert(item("minecraft:emerald", 10), RoutingMode::Auto)
        .unwrap();
    assert_eq!(outcome.inserted, 10);
    assert_eq!(loaded.total_items(), network.total_items() + 10);
}

#[test]
fn bad_versions_and_slot_counts_are_rejected() {
    let mut network = network();
    network
        .link_chest(BlockPos::new(0, 64, 0), RegionId(0), ChestRole::Input, [])
        .unwrap();
    let mut snapshot = network.snapshot();
    snapshot.version = NETWORK_VERSION + 1;
    assert!(StorageNetwork::from_snapshot(snapshot, storage()).is_err());

    let mut snapshot = network.snapshot();
    snapshot.chests[0].slots.push(None);
    assert!(StorageNetwork::from_snapshot(snapshot, storage()).is_err());
}

#[test]
fn missing_file_loads_an_empty_network() {
    let dir = tempfile::tempdir().unwrap();
    let network = StorageNetwork::load(dir.path().join("missing.json"), storage()).unwrap();
    assert!(network.is_empty());
    assert_eq!(network.total_items(), 0);
}
