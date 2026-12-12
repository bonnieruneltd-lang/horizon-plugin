mod common;

use common::*;
use horizon_blockentity::{BlockEntity, BlockEntityKind, ItemStack};
use horizon_core::config::ItemActivator;
use horizon_core::{BlockPos, Direction, RegionId};
use horizon_customitems::RecordingSink;
use horizon_persistence::{RegionStore, Snapshot};
use horizon_storage::{piston_move, MemoryWorld, PistonMoveRequest, PistonRules, PistonWorld};

fn item_bytes(item: &ItemStack) -> Vec<u8> {
    horizon_nbt::to_bytes(&horizon_nbt::NamedTag::root(item.to_nbt()))
}

fn activated_item() -> ItemStack {
    let engine = engine();
    let mut item = engine.create("horizon:magic_wand").unwrap();
    engine.set_variable(&mut item, "mana", 25).unwrap();
    engine
        .activate(
            &mut item,
            ItemActivator::RightClick,
            100,
            "alice",
            &mut RecordingSink::default(),
        )
        .unwrap();
    item
}

#[test]
fn custom_item_survives_inventory_save_load_and_region_restart() {
    let item = activated_item();
    let mut chest = BlockEntity::new(BlockEntityKind::Chest, BlockPos::new(1, 64, 0));
    chest.set_item(item.clone()).unwrap();

    let encoded = chest.to_bytes();
    let decoded = BlockEntity::from_bytes(&encoded).unwrap();
    let restored = decoded.item(0).expect("slot restored");
    assert_eq!(restored.to_nbt(), item.to_nbt(), "inventory NBT identical");

    let dir = tempfile::tempdir().unwrap();
    let store = RegionStore::new(dir.path());
    store
        .save(&Snapshot::new(RegionId(0), vec![decoded]))
        .unwrap();
    let loaded = store.load(RegionId(0)).unwrap().unwrap();
    let after_restart = loaded.entities[0].item(0).unwrap();
    assert_eq!(after_restart.to_nbt(), item.to_nbt());
    assert_eq!(item_bytes(after_restart), item_bytes(&item));
    let state = engine().read_state(after_restart).unwrap();
    assert_eq!(state.charges, 2);
    assert_eq!(state.uses, 1);
    assert_eq!(state.cooldown_until, 120);
    assert_eq!(state.variables["mana"], 25);
}

#[test]
fn custom_item_survives_chest_transfer() {
    let item = activated_item();
    let mut source = BlockEntity::new(BlockEntityKind::Chest, BlockPos::new(1, 64, 0));
    source.set_item(item.clone()).unwrap();
    let mut destination = BlockEntity::new(BlockEntityKind::Barrel, BlockPos::new(2, 64, 0));

    let moved = source.remove_item(0).expect("item removed");
    destination.set_item(moved).unwrap();
    assert!(source.item(0).is_none());
    let transferred = destination.item(0).unwrap();
    assert_eq!(transferred.to_nbt(), item.to_nbt());
}

#[test]
fn custom_item_survives_a_piston_move() {
    let item = activated_item();
    let mut world = MemoryWorld::default();
    world.load_region(RegionId(0));
    let source = BlockPos::new(1, 64, 0);
    let mut chest = BlockEntity::new(BlockEntityKind::Chest, source);
    chest.set_item(item.clone()).unwrap();
    world.insert_container(source, chest);

    let mut rules = PistonRules::from_shipped().unwrap();
    rules.pushable_storage = true;
    let outcome = piston_move(
        &mut world,
        &PistonMoveRequest::push(BlockPos::new(0, 64, 0), Direction::East),
        &rules,
    );
    assert!(outcome.receipt().is_some(), "chest should move");
    assert_eq!(world.block(source), horizon_storage::BlockKind::Air);
    let destination = BlockPos::new(2, 64, 0);
    let moved = world.block_entity(destination).unwrap().item(0).unwrap();
    assert_eq!(moved.to_nbt(), item.to_nbt());
    assert_eq!(item_bytes(moved), item_bytes(&item));
}
