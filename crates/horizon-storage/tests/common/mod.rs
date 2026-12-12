#![allow(dead_code)]

use horizon_blockentity::{BlockEntity, BlockEntityKind, FurnaceState, ItemStack};
use horizon_core::{BlockPos, RegionId};
use horizon_nbt::NbtTag;
use horizon_storage::{MemoryWorld, PistonRules};

pub fn rules() -> PistonRules {
    let mut rules = PistonRules::from_shipped().expect("shipped storage rules parse");
    rules.pushable_storage = true;
    rules
}

pub fn world(loaded_regions: &[u32]) -> MemoryWorld {
    let mut world = MemoryWorld::default();
    for region in loaded_regions {
        world.load_region(RegionId(*region));
    }
    world
}

pub fn fancy_item(slot: u8) -> ItemStack {
    let mut item = ItemStack::new(slot, "minecraft:diamond_sword", 1)
        .with_custom_name(r#"{"text":"Excalibur","italic":false}"#)
        .with_damage(37)
        .with_custom_data(NbtTag::compound([
            ("points", NbtTag::Int(9)),
            ("owner", NbtTag::String("steve".into())),
        ]));
    item.extra
        .insert("FutureComponent".into(), NbtTag::String("kept".into()));
    item
}

pub fn chest(pos: BlockPos, items: Vec<ItemStack>) -> BlockEntity {
    let mut chest = BlockEntity::new(BlockEntityKind::Chest, pos);
    for item in items {
        chest.set_item(item).expect("valid chest slot");
    }
    chest
}

pub fn barrel(pos: BlockPos) -> BlockEntity {
    let mut barrel = BlockEntity::new(BlockEntityKind::Barrel, pos)
        .with_custom_name(r#"{"text":"Vault"}"#)
        .with_lock("horizon:key")
        .with_extra("HorizonMarker", NbtTag::Long(77));
    barrel.set_item(fancy_item(4)).unwrap();
    barrel
}

pub fn shulker(pos: BlockPos) -> BlockEntity {
    let mut shulker = BlockEntity::new(BlockEntityKind::ShulkerBox, pos);
    for slot in 0..27u8 {
        shulker
            .set_item(
                ItemStack::new(slot, "minecraft:emerald", (slot % 64) + 1)
                    .with_custom_data(NbtTag::compound([("slot", NbtTag::Byte(slot as i8))])),
            )
            .unwrap();
    }
    shulker
}

pub fn furnace(pos: BlockPos) -> BlockEntity {
    let mut furnace = BlockEntity::new(BlockEntityKind::Furnace, pos);
    furnace.furnace = Some(FurnaceState {
        burn_time: 1234,
        cook_time: 88,
        cook_time_total: 200,
        recipes_used: [("minecraft:iron_ingot".to_string(), 3)]
            .into_iter()
            .collect(),
    });
    furnace
        .set_item(ItemStack::new(0, "minecraft:raw_iron", 5))
        .unwrap();
    furnace
        .set_item(ItemStack::new(1, "minecraft:coal", 2))
        .unwrap();
    furnace
        .set_item(ItemStack::new(2, "minecraft:iron_ingot", 1))
        .unwrap();
    furnace
}

pub fn hopper(pos: BlockPos) -> BlockEntity {
    let mut hopper = BlockEntity::new(BlockEntityKind::Hopper, pos);
    hopper.hopper_cooldown = Some(7);
    hopper
        .set_item(ItemStack::new(0, "minecraft:gold_ingot", 12))
        .unwrap();
    hopper
}

pub fn dropper(pos: BlockPos) -> BlockEntity {
    let mut dropper = BlockEntity::new(BlockEntityKind::Dropper, pos);
    dropper.dropper_disabled = Some(true);
    dropper
        .set_item(ItemStack::new(3, "minecraft:arrow", 16))
        .unwrap();
    dropper
}

/// Compares every field in the section 2.2 preservation table, plus the
/// item-level NBT bytes.
pub fn assert_preserved(before: &BlockEntity, after: &BlockEntity, destination: BlockPos) {
    assert_eq!(after.kind, before.kind, "kind");
    assert_eq!(after.pos, destination, "position updated to destination");
    assert_eq!(after.items, before.items, "items and slots");
    assert_eq!(
        after.items_present, before.items_present,
        "items tag presence"
    );
    assert_eq!(after.custom_name, before.custom_name, "CustomName");
    assert_eq!(after.lock, before.lock, "Lock");
    assert_eq!(after.furnace, before.furnace, "furnace timers/recipes");
    assert_eq!(
        after.hopper_cooldown, before.hopper_cooldown,
        "TransferCooldown"
    );
    assert_eq!(after.dropper_disabled, before.dropper_disabled, "Disabled");
    assert_eq!(after.brewing, before.brewing, "brewing state");
    assert_eq!(after.extra, before.extra, "unknown NBT fields");
    for (expected, actual) in before.items.iter().zip(&after.items) {
        assert_eq!(actual.to_nbt(), expected.to_nbt(), "item NBT bytes");
    }
}
