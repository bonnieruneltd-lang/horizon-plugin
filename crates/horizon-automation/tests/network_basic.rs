mod common;

use common::*;
use horizon_automation::{ChestRole, NetworkError, NetworkItem, RoutingMode, StorageNetwork};
use horizon_core::{BlockPos, RegionId};

#[test]
fn linked_chests_fill_across_slots_and_merge_existing_stacks() {
    let mut settings = storage();
    settings.chest_slots = 1;
    let mut network = StorageNetwork::new("basic", settings);
    let a = network
        .link_chest(BlockPos::new(0, 64, 0), RegionId(0), ChestRole::Input, [])
        .unwrap();
    let b = network
        .link_chest(BlockPos::new(1, 64, 0), RegionId(0), ChestRole::Input, [])
        .unwrap();
    assert_eq!(network.len(), 2);

    let first = network
        .insert(item("minecraft:diamond", 100), RoutingMode::Auto)
        .unwrap();
    assert_eq!(first.inserted, 100);
    assert_eq!(first.remaining, 0);
    assert_eq!(first.chests, vec![a, b]);
    assert_eq!(network.total_items(), 100);
    assert_eq!(
        network.chest(a).unwrap().slots[0].as_ref().unwrap().count,
        64
    );
    assert_eq!(
        network.chest(b).unwrap().slots[0].as_ref().unwrap().count,
        36
    );

    // Existing stacks are topped up before using a fresh slot.
    let second = network
        .insert(item("minecraft:diamond", 10), RoutingMode::Auto)
        .unwrap();
    assert_eq!(second.inserted, 10);
    assert_eq!(
        network.chest(b).unwrap().slots[0].as_ref().unwrap().count,
        46
    );
    assert_eq!(network.total_items(), 110);

    let extracted = network.extract("minecraft:diamond", None, 50).unwrap();
    assert_eq!(extracted.extracted, 50);
    assert_eq!(network.total_items(), 60);
    let list = network.terminal_list();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].item.count, 60);
    assert_eq!(list[0].chests, 2);
}

#[test]
fn full_chests_report_remaining_and_unlink_returns_contents() {
    let mut settings = storage();
    settings.chest_slots = 1;
    settings.max_stack = 4;
    let mut network = StorageNetwork::new("tiny", settings);
    let id = network
        .link_chest(BlockPos::new(0, 64, 0), RegionId(0), ChestRole::Input, [])
        .unwrap();
    let outcome = network
        .insert(item("minecraft:stone", 10), RoutingMode::Auto)
        .unwrap();
    assert_eq!(outcome.inserted, 4);
    assert_eq!(outcome.remaining, 6);
    assert_eq!(network.total_items(), 4);

    let chest = network.unlink_chest(id).unwrap();
    assert_eq!(chest.slots[0].as_ref().unwrap().count, 4);
    assert_eq!(network.total_items(), 0);
    assert!(network.chest(id).is_none());
}

#[test]
fn disabled_networks_and_invalid_items_are_rejected() {
    let mut settings = storage();
    settings.enabled = false;
    let mut network = StorageNetwork::new("disabled", settings);
    assert!(matches!(
        network.link_chest(BlockPos::new(0, 64, 0), RegionId(0), ChestRole::Input, []),
        Err(NetworkError::Disabled)
    ));

    let mut network = self::network();
    network
        .link_chest(BlockPos::new(0, 64, 0), RegionId(0), ChestRole::Input, [])
        .unwrap();
    assert!(matches!(
        network.insert(NetworkItem::new("", 1), RoutingMode::Auto),
        Err(NetworkError::InvalidItem)
    ));
    assert!(matches!(
        network.insert(NetworkItem::new("minecraft:stone", 0), RoutingMode::Auto),
        Err(NetworkError::InvalidItem)
    ));
}

#[test]
fn item_nbt_round_trips_through_the_network() {
    let mut tag = horizon_nbt::NbtTag::empty_compound();
    tag.insert("custom_data", horizon_nbt::NbtTag::empty_compound());
    let stack =
        horizon_blockentity::ItemStack::new(0, "minecraft:diamond_sword", 1).with_tag(tag.clone());
    let network_item = NetworkItem::from_item_stack(&stack).unwrap();
    assert!(network_item.nbt.is_some());
    let restored = network_item.to_item_stack(0).unwrap();
    assert_eq!(restored.id, stack.id);
    assert_eq!(restored.tag, Some(tag));

    let mut network = self::network();
    network
        .link_chest(BlockPos::new(0, 64, 0), RegionId(0), ChestRole::Input, [])
        .unwrap();
    network
        .insert(network_item.clone(), RoutingMode::Auto)
        .unwrap();
    let withdrawn = network
        .extract("minecraft:diamond_sword", network_item.nbt.as_deref(), 1)
        .unwrap();
    assert_eq!(withdrawn.item.unwrap().nbt, network_item.nbt);
}
