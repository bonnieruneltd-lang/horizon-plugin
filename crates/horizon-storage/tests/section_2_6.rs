mod common;

use common::*;
use horizon_blockentity::{BlockEntity, BlockEntityKind, FurnaceState};
use horizon_core::config::CrossRegionMove;
use horizon_core::{BlockPos, Direction, RegionId};
use horizon_persistence::RegionStore;
use horizon_storage::{
    piston_move, BlockKind, MemoryWorld, MoveOutcome, MoveRefusal, PistonMoveRequest, PistonWorld,
};

fn push_east(world: &mut MemoryWorld, piston_x: i32) -> MoveOutcome {
    piston_move(
        world,
        &PistonMoveRequest::push(BlockPos::new(piston_x, 64, 0), Direction::East),
        &rules(),
    )
}

#[test]
fn section_2_6_1_item_for_item_equality_on_chest_push() {
    let mut world = world(&[0]);
    let source = BlockPos::new(1, 64, 0);
    let destination = BlockPos::new(2, 64, 0);
    let before = chest(source, vec![fancy_item(0), fancy_item(7)]);
    world.insert_container(source, before.clone());

    let outcome = push_east(&mut world, 0);
    let receipt = outcome.receipt().expect("chest should move");
    assert_eq!(receipt.chain_len, 1);
    assert_eq!(receipt.moved_stacks, 2);
    assert_eq!(receipt.cleared, vec![source]);
    assert_eq!(receipt.placed, vec![destination]);
    assert_eq!(receipt.restored, vec![destination]);
    assert_eq!(receipt.dirty_regions, vec![RegionId(0)]);

    assert_eq!(world.block(source), BlockKind::Air);
    assert!(
        world.block_entity(source).is_none(),
        "no orphan at the source"
    );
    assert_eq!(world.block(destination), BlockKind::Chest);
    let after = world
        .block_entity(destination)
        .expect("restored at destination");
    assert_preserved(&before, after, destination);

    for expected in &before.items {
        let actual = after.item(expected.slot).expect("slot survived");
        assert_eq!(actual.to_nbt(), expected.to_nbt(), "item NBT byte equality");
        assert_eq!(actual.custom_name(), expected.custom_name());
        assert_eq!(actual.damage(), expected.damage());
        assert_eq!(actual.custom_data(), expected.custom_data());
    }
}

#[test]
fn section_2_6_named_and_locked_barrel_survives_intact() {
    let mut world = world(&[0]);
    let source = BlockPos::new(1, 64, 0);
    let destination = BlockPos::new(2, 64, 0);
    let before = barrel(source);
    world.insert_container(source, before.clone());

    let receipt = push_east(&mut world, 0)
        .receipt()
        .expect("barrel should move")
        .clone();
    assert_eq!(receipt.moved_entities, 1);
    let after = world
        .block_entity(destination)
        .expect("barrel at destination");
    assert_preserved(&before, after, destination);
    assert_eq!(after.custom_name, Some(r#"{"text":"Vault"}"#.to_string()));
    assert_eq!(after.lock.as_deref(), Some("horizon:key"));
    assert_eq!(
        after.extra.get("HorizonMarker"),
        before.extra.get("HorizonMarker")
    );
}

#[test]
fn section_2_6_3_shulker_contents_and_slot_order_survive() {
    let mut world = world(&[0]);
    let source = BlockPos::new(1, 64, 0);
    let destination = BlockPos::new(2, 64, 0);
    let before = shulker(source);
    assert_eq!(before.items.len(), 27);
    world.insert_container(source, before.clone());

    push_east(&mut world, 0)
        .receipt()
        .expect("shulker should move");
    let after = world
        .block_entity(destination)
        .expect("shulker at destination");
    assert_preserved(&before, after, destination);
    assert_eq!(after.items.len(), 27);
    let slots: Vec<u8> = after.items.iter().map(|item| item.slot).collect();
    assert_eq!(slots, (0..27u8).collect::<Vec<_>>());
    for item in &after.items {
        assert_eq!(
            item.custom_data().and_then(|data| data.get_i8("slot")),
            Some(item.slot as i8)
        );
    }
}

#[test]
fn section_2_6_2_mid_cook_furnace_timers_continue() {
    let mut world = world(&[0]);
    let source = BlockPos::new(1, 64, 0);
    let destination = BlockPos::new(2, 64, 0);
    let before = furnace(source);
    world.insert_container(source, before.clone());

    push_east(&mut world, 0)
        .receipt()
        .expect("furnace should move");
    let after = world
        .block_entity(destination)
        .expect("furnace at destination");
    assert_preserved(&before, after, destination);
    let state = after.furnace.as_ref().expect("furnace state");
    assert_eq!(state.burn_time, 1234);
    assert_eq!(state.cook_time, 88);
    assert_eq!(state.cook_time_total, 200);
    assert_eq!(state.recipes_used.get("minecraft:iron_ingot"), Some(&3));

    // The next furnace tick continues from the restored values.
    let mut next_tick = state.clone();
    next_tick.cook_time += 1;
    assert_eq!(next_tick.cook_time, 89);
    assert_eq!(next_tick.burn_time, 1234);
}

#[test]
fn section_2_6_4_hopper_transfer_cooldown_survives() {
    let mut world = world(&[0]);
    let source = BlockPos::new(1, 64, 0);
    let destination = BlockPos::new(2, 64, 0);
    let before = hopper(source);
    world.insert_container(source, before.clone());

    push_east(&mut world, 0)
        .receipt()
        .expect("hopper should move");
    let after = world
        .block_entity(destination)
        .expect("hopper at destination");
    assert_preserved(&before, after, destination);
    assert_eq!(after.hopper_cooldown, Some(7));
}

#[test]
fn section_2_6_5_dropper_disabled_flag_survives() {
    let mut world = world(&[0]);
    let source = BlockPos::new(1, 64, 0);
    let destination = BlockPos::new(2, 64, 0);
    let before = dropper(source);
    world.insert_container(source, before.clone());

    push_east(&mut world, 0)
        .receipt()
        .expect("dropper should move");
    let after = world
        .block_entity(destination)
        .expect("dropper at destination");
    assert_preserved(&before, after, destination);
    assert_eq!(after.dropper_disabled, Some(true));
}

#[test]
fn section_2_6_6_occupied_destination_refuses_without_item_loss() {
    let mut world = world(&[0]);
    let source = BlockPos::new(1, 64, 0);
    let destination = BlockPos::new(2, 64, 0);
    let before = chest(source, vec![fancy_item(0), fancy_item(3)]);
    let before_bytes = before.to_bytes();
    world.insert_container(source, before.clone());
    world.set_block(destination, BlockKind::Solid);

    let outcome = push_east(&mut world, 0);
    assert!(matches!(
        outcome,
        MoveOutcome::Refused(MoveRefusal::OccupiedDestination { pos }) if pos == destination
    ));
    assert_eq!(world.block(source), BlockKind::Chest);
    assert_eq!(world.block_entity(source).unwrap().to_bytes(), before_bytes);
    assert_eq!(world.block(destination), BlockKind::Solid);
    assert!(world.block_entity(destination).is_none());
    assert_eq!(world.entity_count(), 1, "no duplicate and no lost chest");
    assert!(
        world.notifications().is_empty(),
        "no notifications on refusal"
    );
    assert!(world.dirty_regions().is_empty(), "nothing to save");
}

#[test]
fn section_2_6_7_double_chest_moves_together_and_refuses_splitting() {
    // Both halves move together.
    let mut world = world(&[0]);
    let left = BlockPos::new(1, 64, 0);
    let right = BlockPos::new(2, 64, 0);
    let left_be = chest(left, vec![fancy_item(0)]);
    let right_be = chest(right, vec![fancy_item(1)]);
    world.insert_container(left, left_be.clone());
    world.insert_container(right, right_be.clone());

    let receipt = push_east(&mut world, 0)
        .receipt()
        .expect("double chest should move together")
        .clone();
    assert_eq!(receipt.chain_len, 2);
    assert_eq!(receipt.cleared, vec![right, left], "clear farthest-first");
    assert_eq!(
        receipt.placed,
        vec![right, BlockPos::new(3, 64, 0)],
        "place from the piston head outward"
    );
    assert_eq!(world.block(left), BlockKind::Air);
    assert_eq!(world.chest_count(), 2, "still exactly one double chest");
    assert_preserved(
        &left_be,
        world.block_entity(BlockPos::new(2, 64, 0)).unwrap(),
        BlockPos::new(2, 64, 0),
    );
    assert_preserved(
        &right_be,
        world.block_entity(BlockPos::new(3, 64, 0)).unwrap(),
        BlockPos::new(3, 64, 0),
    );

    // Splitting the pair is refused under require_both.
    let mut split = common::world(&[0]);
    let half = BlockPos::new(1, 64, 0);
    let partner = BlockPos::new(1, 64, 1);
    let half_be = chest(half, vec![fancy_item(0)]);
    split.insert_container(half, half_be.clone());
    split.insert_container(partner, chest(partner, Vec::new()));
    let outcome = push_east(&mut split, 0);
    assert!(matches!(
        outcome,
        MoveOutcome::Refused(MoveRefusal::MissingDoubleChestHalf {
            pos,
            partner: reported,
        }) if pos == half && reported == partner
    ));
    assert_eq!(split.block(half), BlockKind::Chest);
    assert_eq!(
        split.block_entity(half).unwrap().to_bytes(),
        half_be.to_bytes()
    );
    assert_eq!(split.entity_count(), 2);
}

#[test]
fn section_2_6_7b_boundary_push_keeps_exactly_one_chest_throughout() {
    let mut world = world(&[0, 1]);
    let source = BlockPos::new(511, 64, 0);
    let destination = BlockPos::new(512, 64, 0);
    let before = chest(source, vec![fancy_item(0), fancy_item(2)]);
    world.insert_container(source, before.clone());

    let mut rules = rules();
    rules.cross_region_move = CrossRegionMove::Allow;
    let outcome = piston_move(
        &mut world,
        &PistonMoveRequest::push(BlockPos::new(510, 64, 0), Direction::East),
        &rules,
    );
    let receipt = outcome.receipt().expect("boundary move allowed").clone();
    assert_eq!(receipt.dirty_regions, vec![RegionId(0), RegionId(1)]);
    assert_eq!(world.chest_count(), 1, "never zero, never two");
    assert_eq!(world.block(source), BlockKind::Air);
    let after = world
        .block_entity(destination)
        .expect("chest at destination");
    assert_preserved(&before, after, destination);
    assert_eq!(world.entity_count(), 1);
}

#[test]
fn section_2_6_10_restart_after_push_is_byte_identical() {
    let mut world = world(&[0]);
    let source = BlockPos::new(1, 64, 0);
    let destination = BlockPos::new(2, 64, 0);
    let before = chest(source, vec![fancy_item(0), fancy_item(9)]);
    world.insert_container(source, before.clone());
    push_east(&mut world, 0)
        .receipt()
        .expect("chest should move");

    let moved = world.block_entity(destination).unwrap().clone();
    let dir = tempfile::tempdir().unwrap();
    let store = RegionStore::new(dir.path());
    store
        .save_entities(RegionId(0), vec![moved.clone()])
        .expect("save immediately after push");

    // Reopen (simulated restart) and verify every stack.
    let reopened = RegionStore::new(dir.path());
    let loaded = reopened
        .load(RegionId(0))
        .expect("load after restart")
        .expect("file exists")
        .entities;
    assert_eq!(loaded.len(), 1);
    let restored = &loaded[0];
    assert_eq!(
        restored.to_bytes(),
        moved.to_bytes(),
        "byte-identical entity"
    );
    assert_eq!(restored.items, before.items, "item-for-item equality");
    for (expected, actual) in before.items.iter().zip(&restored.items) {
        assert_eq!(actual.to_nbt(), expected.to_nbt(), "item NBT after restart");
    }

    // Saving the reloaded entity again must not change a byte.
    reopened
        .save_entities(RegionId(0), loaded.clone())
        .expect("re-save after restart");
    let again = reopened.load(RegionId(0)).unwrap().unwrap();
    assert_eq!(again.entities, loaded);
}

#[test]
fn every_supported_container_kind_restores_every_field() {
    for kind in [
        BlockEntityKind::Chest,
        BlockEntityKind::TrappedChest,
        BlockEntityKind::Barrel,
        BlockEntityKind::ShulkerBox,
        BlockEntityKind::Hopper,
        BlockEntityKind::Dropper,
        BlockEntityKind::Dispenser,
        BlockEntityKind::Furnace,
        BlockEntityKind::BlastFurnace,
        BlockEntityKind::Smoker,
    ] {
        let mut world = world(&[0]);
        let source = BlockPos::new(1, 64, 0);
        let destination = BlockPos::new(2, 64, 0);
        let mut before = BlockEntity::new(kind, source)
            .with_custom_name(r#"{"text":"Kept"}"#)
            .with_lock("horizon:key")
            .with_extra("HorizonMarker", horizon_nbt::NbtTag::Long(11));
        if kind.is_furnace() {
            before.furnace = Some(FurnaceState {
                burn_time: 1234,
                cook_time: 88,
                cook_time_total: 200,
                recipes_used: [("minecraft:iron_ingot".to_string(), 3)]
                    .into_iter()
                    .collect(),
            });
        }
        if kind == BlockEntityKind::Hopper {
            before.hopper_cooldown = Some(7);
        }
        if matches!(kind, BlockEntityKind::Dropper | BlockEntityKind::Dispenser) {
            before.dropper_disabled = Some(true);
        }
        before.set_item(fancy_item(0).with_count(1)).unwrap();
        world.insert_container(source, before.clone());

        let outcome = push_east(&mut world, 0);
        assert!(
            outcome.receipt().is_some(),
            "{kind:?} should move with every field"
        );
        let after = world
            .block_entity(destination)
            .unwrap_or_else(|| panic!("{kind:?} missing at destination"));
        assert_eq!(after.kind, kind);
        assert_preserved(&before, after, destination);
        assert_eq!(world.entity_count(), 1, "{kind:?} entity leak");
        assert!(world.block_entity(source).is_none());
    }
}
