use horizon_blockentity::*;
use horizon_core::BlockPos;
use horizon_nbt::NbtTag;
use std::time::{Duration, Instant};

fn sample_stack(slot: u8) -> ItemStack {
    ItemStack::new(slot, "minecraft:diamond_sword", 1)
        .with_custom_name(r#"{"text":"Excalibur","italic":false}"#)
        .with_damage(37)
        .with_custom_data(NbtTag::compound([
            ("points", NbtTag::Int(9)),
            ("owner", NbtTag::String("steve".into())),
        ]))
}

fn sample(kind: BlockEntityKind) -> BlockEntity {
    let mut be = BlockEntity::new(kind, BlockPos::new(12, 64, -30))
        .with_custom_name(r#"{"text":"Vault"}"#)
        .with_lock("horizon:key")
        .with_extra("HorizonMarker", NbtTag::Long(77));
    for slot in 0..kind.slot_count() {
        let stack = sample_stack(slot as u8).with_count((slot as u8 % 64) + 1);
        be.set_item(stack).unwrap();
    }
    if kind.is_furnace() {
        be.furnace = Some(FurnaceState {
            burn_time: 1234,
            cook_time: 88,
            cook_time_total: 200,
            recipes_used: [("minecraft:iron_ingot".to_string(), 3)]
                .into_iter()
                .collect(),
        });
    }
    if kind == BlockEntityKind::Hopper {
        be.hopper_cooldown = Some(7);
    }
    if matches!(kind, BlockEntityKind::Dropper | BlockEntityKind::Dispenser) {
        be.dropper_disabled = Some(true);
    }
    if kind == BlockEntityKind::BrewingStand {
        be.brewing = Some(BrewingState {
            brew_time: 123,
            fuel: 4,
        });
    }
    be
}

#[test]
fn stable_type_ids_are_a_frozen_table() {
    let expected: &[(BlockEntityKind, u16, &str)] = &[
        (BlockEntityKind::Chest, 1, "minecraft:chest"),
        (BlockEntityKind::TrappedChest, 2, "minecraft:trapped_chest"),
        (BlockEntityKind::Barrel, 3, "minecraft:barrel"),
        (BlockEntityKind::ShulkerBox, 4, "minecraft:shulker_box"),
        (BlockEntityKind::Furnace, 5, "minecraft:furnace"),
        (BlockEntityKind::BlastFurnace, 6, "minecraft:blast_furnace"),
        (BlockEntityKind::Smoker, 7, "minecraft:smoker"),
        (BlockEntityKind::Hopper, 8, "minecraft:hopper"),
        (BlockEntityKind::Dropper, 9, "minecraft:dropper"),
        (BlockEntityKind::Dispenser, 10, "minecraft:dispenser"),
        (BlockEntityKind::BrewingStand, 11, "minecraft:brewing_stand"),
        (BlockEntityKind::Beacon, 12, "minecraft:beacon"),
        (BlockEntityKind::Sign, 13, "minecraft:sign"),
        (BlockEntityKind::Jukebox, 14, "minecraft:jukebox"),
        (BlockEntityKind::Campfire, 15, "minecraft:campfire"),
    ];
    for (kind, id, nbt_id) in expected {
        assert_eq!(kind.numeric(), *id);
        assert_eq!(kind.nbt_id(), *nbt_id);
        assert_eq!(BlockEntityKind::from_numeric(*id).unwrap(), *kind);
        assert_eq!(BlockEntityKind::from_nbt_id(nbt_id).unwrap(), *kind);
        assert_eq!(
            BlockEntityKind::from_nbt_id(nbt_id.trim_start_matches("minecraft:")).unwrap(),
            *kind
        );
    }
    assert_eq!(BlockEntityKind::ALL.len(), expected.len());
}

#[test]
fn every_container_type_round_trips_byte_identically() {
    for kind in BlockEntityKind::ALL {
        let entity = sample(kind);
        let bytes = entity.to_bytes();
        let decoded = BlockEntity::from_bytes(&bytes)
            .unwrap_or_else(|e| panic!("{kind:?} failed to decode: {e}"));
        assert_eq!(decoded, entity, "{kind:?} semantic round trip");
        assert_eq!(decoded.to_bytes(), bytes, "{kind:?} byte round trip");
        assert_eq!(decoded.content_checksum(), entity.content_checksum());
        assert_eq!(BlockEntity::from_nbt(&entity.to_nbt()).unwrap(), entity);
    }
}

#[test]
fn item_stacks_preserve_custom_data_damage_and_unknown_fields() {
    let item =
        sample_stack(3).with_component_custom_data(NbtTag::compound([("future", NbtTag::Byte(1))]));
    let mut chest = BlockEntity::new(BlockEntityKind::Chest, BlockPos::new(0, 0, 0));
    chest.set_item(item.clone()).unwrap();
    let decoded = BlockEntity::from_bytes(&chest.to_bytes()).unwrap();
    let restored = decoded.item(3).expect("slot 3 survived");
    assert_eq!(restored, &item);
    assert_eq!(
        restored.custom_name(),
        Some(r#"{"text":"Excalibur","italic":false}"#)
    );
    assert_eq!(restored.damage(), 37);
    assert_eq!(
        restored.custom_data().and_then(|d| d.get_i32("points")),
        Some(9)
    );
    assert!(restored.to_nbt().get("components").is_some());
    assert_eq!(round_trip_item(&item).unwrap(), item);
}

#[test]
fn decode_rejects_corruption_instead_of_losing_items() {
    let mut chest = BlockEntity::new(BlockEntityKind::Chest, BlockPos::new(0, 0, 0));
    chest
        .set_item(ItemStack::new(0, "minecraft:stone", 1))
        .unwrap();
    let mut dup = chest.to_nbt();
    let items = dup.tag.get_list("Items").unwrap().to_vec();
    let mut map = dup.tag.as_compound().unwrap().clone();
    let mut both = items.clone();
    both.push(items[0].clone());
    map.insert("Items".into(), NbtTag::List(both));
    dup.tag = NbtTag::Compound(map);
    assert!(matches!(
        BlockEntity::from_nbt(&dup),
        Err(BeError::DuplicateSlot(0))
    ));

    let mut hopper = BlockEntity::new(BlockEntityKind::Hopper, BlockPos::new(0, 0, 0));
    let mut tag = hopper.to_nbt();
    tag.tag.insert(
        "Items",
        NbtTag::List(vec![ItemStack::new(9, "minecraft:stone", 1).to_nbt()]),
    );
    assert!(matches!(
        BlockEntity::from_nbt(&tag),
        Err(BeError::SlotOutOfRange { .. })
    ));
    hopper
        .set_item(ItemStack::new(4, "minecraft:stone", 1))
        .unwrap();

    let mut bad = chest.to_nbt();
    bad.tag
        .insert("id", NbtTag::String("minecraft:not_a_block".into()));
    assert!(matches!(
        BlockEntity::from_nbt(&bad),
        Err(BeError::UnknownBlockEntityId(_))
    ));
}

#[test]
fn region_snapshot_round_trip_is_order_independent() {
    let mut entities = Vec::new();
    for (i, kind) in [
        BlockEntityKind::Chest,
        BlockEntityKind::Furnace,
        BlockEntityKind::ShulkerBox,
        BlockEntityKind::Hopper,
    ]
    .into_iter()
    .enumerate()
    {
        let mut be = sample(kind);
        be.pos = BlockPos::new(i as i32, 64, 0);
        entities.push(be);
    }
    let named = encode_region_snapshot(&entities);
    assert_eq!(decode_region_snapshot(&named).unwrap(), entities);
    let shuffled: Vec<BlockEntity> = entities.iter().rev().cloned().collect();
    assert_eq!(
        encode_region_snapshot(&shuffled),
        named,
        "snapshot is canonical"
    );
}

#[test]
fn ten_thousand_block_entities_load_without_a_latency_spike() {
    const COUNT: usize = 10_000;
    let template = sample(BlockEntityKind::Chest);
    let blob = template.to_bytes();
    let blobs: Vec<&[u8]> = (0..COUNT).map(|_| blob.as_slice()).collect();

    let mut samples = Vec::with_capacity(COUNT);
    let start = Instant::now();
    let mut loaded = 0usize;
    for bytes in blobs {
        let t = Instant::now();
        let entity = BlockEntity::from_bytes(bytes).unwrap();
        samples.push(t.elapsed());
        assert_eq!(entity.items.len(), 27);
        loaded += 1;
    }
    let total = start.elapsed();
    assert_eq!(loaded, COUNT);

    samples.sort();
    let median = samples[COUNT / 2];
    let p99 = samples[COUNT * 99 / 100];
    let max = *samples.last().unwrap();
    eprintln!("10k block entities: total={total:?} median={median:?} p99={p99:?} max={max:?}");
    assert!(total < Duration::from_secs(30), "10k load took {total:?}");
    assert!(
        median < Duration::from_millis(1),
        "median decode {median:?}"
    );
    assert!(
        max < Duration::from_millis(100),
        "latency spike: one decode took {max:?}"
    );
    assert!(
        p99 < median.saturating_mul(100).max(Duration::from_millis(10)),
        "p99 {p99:?} vs median {median:?}"
    );
}
