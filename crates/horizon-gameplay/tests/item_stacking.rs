mod common;

use common::*;
use horizon_core::{BlockPos, RegionId};
use horizon_gameplay::{DroppedStack, ItemStacker};
use horizon_nbt::NbtTag;

fn pos() -> BlockPos {
    BlockPos::new(0, 64, 0)
}

#[test]
fn same_item_within_radius_merges_up_to_the_max_stack() {
    let mut stacker = ItemStacker::new();
    let cfg = stacking();
    let first = stacker.spawn(
        DroppedStack::new("minecraft:diamond", 32),
        pos(),
        RegionId(0),
        Some("alice"),
        0,
        &cfg,
    );
    assert_eq!(first.new_ids.len(), 1);
    assert_eq!(stacker.len(), 1);
    assert_eq!(stacker.get(first.new_ids[0]).unwrap().stack.count, 32);

    let second = stacker.spawn(
        DroppedStack::new("minecraft:diamond", 32),
        pos(),
        RegionId(0),
        Some("alice"),
        0,
        &cfg,
    );
    assert_eq!(second.merged, vec![first.new_ids[0]]);
    assert!(second.new_ids.is_empty());
    assert_eq!(stacker.get(first.new_ids[0]).unwrap().stack.count, 64);

    let third = stacker.spawn(
        DroppedStack::new("minecraft:diamond", 32),
        pos(),
        RegionId(0),
        Some("alice"),
        0,
        &cfg,
    );
    assert_eq!(third.new_ids.len(), 1);
    assert_eq!(stacker.len(), 2);
    assert_eq!(stacker.get(third.new_ids[0]).unwrap().stack.count, 32);
}

#[test]
fn radius_identity_and_owner_rules_prevent_wrong_merges() {
    let mut stacker = ItemStacker::new();
    let cfg = stacking();
    let base = stacker.spawn(
        DroppedStack::new("minecraft:diamond", 10),
        pos(),
        RegionId(0),
        Some("alice"),
        0,
        &cfg,
    );

    let far = stacker.spawn(
        DroppedStack::new("minecraft:diamond", 10),
        BlockPos::new(10, 64, 0),
        RegionId(0),
        Some("alice"),
        0,
        &cfg,
    );
    assert!(far.merged.is_empty());

    let other_item = stacker.spawn(
        DroppedStack::new("minecraft:emerald", 10),
        pos(),
        RegionId(0),
        Some("alice"),
        0,
        &cfg,
    );
    assert!(other_item.merged.is_empty());

    let tagged = stacker.spawn(
        DroppedStack::new("minecraft:diamond", 10).with_tag(NbtTag::compound([(
            "custom_data",
            NbtTag::compound([("points", NbtTag::Int(1))]),
        )])),
        pos(),
        RegionId(0),
        Some("alice"),
        0,
        &cfg,
    );
    assert!(tagged.merged.is_empty());

    let mut strict = cfg;
    strict.merge_same_owner_only = true;
    let other_owner = stacker.spawn(
        DroppedStack::new("minecraft:diamond", 5),
        pos(),
        RegionId(0),
        Some("bob"),
        0,
        &strict,
    );
    assert!(other_owner.merged.is_empty());
    assert!(
        !other_owner.merged.contains(&base.new_ids[0]),
        "different owner must not merge"
    );
}

#[test]
fn regions_never_share_a_stack_even_at_the_same_position() {
    let mut stacker = ItemStacker::new();
    let cfg = stacking();
    let region0 = stacker.spawn(
        DroppedStack::new("minecraft:diamond", 10),
        pos(),
        RegionId(0),
        None,
        0,
        &cfg,
    );
    let region1 = stacker.spawn(
        DroppedStack::new("minecraft:diamond", 10),
        pos(),
        RegionId(1),
        None,
        0,
        &cfg,
    );
    assert!(region1.merged.is_empty());
    assert_eq!(stacker.len(), 2);
    assert_eq!(stacker.get(region0.new_ids[0]).unwrap().region, RegionId(0));
    assert_eq!(stacker.get(region1.new_ids[0]).unwrap().region, RegionId(1));
}

#[test]
fn disabled_stacking_keeps_drops_separate() {
    let mut cfg = stacking();
    cfg.enabled = false;
    let mut stacker = ItemStacker::new();
    stacker.spawn(
        DroppedStack::new("minecraft:diamond", 10),
        pos(),
        RegionId(0),
        None,
        0,
        &cfg,
    );
    let second = stacker.spawn(
        DroppedStack::new("minecraft:diamond", 10),
        pos(),
        RegionId(0),
        None,
        0,
        &cfg,
    );
    assert!(second.merged.is_empty());
    assert_eq!(stacker.len(), 2);
}

#[test]
fn hopper_pickup_merges_whole_drops_without_item_loss() {
    let mut stacker = ItemStacker::new();
    let mut cfg = stacking();
    cfg.enabled = false; // create separate drops for this test
    let first = stacker.spawn(
        DroppedStack::new("minecraft:diamond", 10),
        pos(),
        RegionId(0),
        None,
        0,
        &cfg,
    );
    let second = stacker.spawn(
        DroppedStack::new("minecraft:diamond", 10),
        pos(),
        RegionId(0),
        None,
        0,
        &cfg,
    );
    let other_region = stacker.spawn(
        DroppedStack::new("minecraft:diamond", 10),
        pos(),
        RegionId(1),
        None,
        0,
        &cfg,
    );

    // The limit only permits one whole 10-item drop.
    let pickup = stacker
        .pickup(pos(), 0.5, RegionId(0), "minecraft:diamond", None, 15)
        .expect("one drop fits");
    assert_eq!(pickup.stack.count, 10);
    assert_eq!(pickup.ids, vec![first.new_ids[0]]);
    assert_eq!(stacker.len(), 2);

    // The remaining region-0 drop is picked next; region 1 is untouched.
    let pickup = stacker
        .pickup(pos(), 0.5, RegionId(0), "minecraft:diamond", None, 64)
        .expect("second drop fits");
    assert_eq!(pickup.ids, vec![second.new_ids[0]]);
    assert_eq!(stacker.len(), 1);
    assert!(stacker.get(other_region.new_ids[0]).is_some());
}

#[test]
fn despawn_age_is_enforced_at_the_tick_boundary() {
    let mut cfg = stacking();
    cfg.despawn_ticks = 100;
    let mut stacker = ItemStacker::new();
    stacker.spawn(
        DroppedStack::new("minecraft:diamond", 1),
        pos(),
        RegionId(0),
        None,
        0,
        &cfg,
    );
    assert!(stacker.tick(99).is_empty());
    let removed = stacker.tick(100);
    assert_eq!(removed.len(), 1);
    assert_eq!(removed[0].despawn_tick, 100);
    assert!(stacker.is_empty());
}
